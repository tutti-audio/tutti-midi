//! Finds and announces Network MIDI 2.0 Hosts on the local network, so a Client does not need to
//! be told a Host's address. It uses DNS-SD over mDNS (M2-124 section 4). An [`Advertisement`]
//! makes your Host visible; a [`Browser`] reports the Hosts others have advertised as
//! [`HostEvent`]s, which [`Browser::next_event`] returns and a [`Builder::notify`] hook announces.
//!
//! # Examples
//!
//! ```no_run
//! use tutti_network_midi_udp::mdns::{Browser, HostEvent};
//!
//! let browser = Browser::new()?;
//! // Hosts arrive as they answer; read what has arrived so far without waiting.
//! while let Some(event) = browser.next_event() {
//!     if let HostEvent::Found(host) = event {
//!         println!("{:?} at {:?}", host.identity, host.addresses);
//!     }
//! }
//! # Ok::<(), tutti_network_midi_udp::Error>(())
//! ```

use std::net::{IpAddr, SocketAddr, SocketAddrV6};
use std::sync::Arc;
use std::time::Duration;

use mdns_sd::{DaemonStatus, ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};
use tutti_network_midi::EndpointIdentity;
use tutti_network_midi::discovery::{
    SERVICE_TYPE, TTL, local_hostname, read_txt, service_instance_name, txt_properties,
};

use crossbeam_queue::ArrayQueue;
use tutti_rt_lock::Mutex;
use tutti_rt_metrics::SharedCounter;
use tutti_rt_panic::catch;
use tutti_units::Losses;
use web_time::Instant;

use crate::Error;
use crate::link::Notify;
use crate::thread::join_unless_current;

/// How long an [`Advertisement`] or a [`Browser`] that is dropped, or that fails to start, waits
/// for its mDNS daemon to stop.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// Asks `daemon` to stop, again while its command queue is full, and waits until it reports that it
/// has: by then it has sent the goodbye of what it published (RFC 6762 section 10.1). Gives up after
/// [`SHUTDOWN_TIMEOUT`]. Returns whether the daemon is known to have stopped. The daemon's thread is
/// the library's and cannot be joined: it ends just after the report.
fn stop(daemon: &ServiceDaemon) -> bool {
    let until = Instant::now() + SHUTDOWN_TIMEOUT;
    loop {
        match daemon.shutdown() {
            Ok(status) => {
                let left = until.saturating_duration_since(Instant::now());
                return matches!(status.recv_timeout(left), Ok(DaemonStatus::Shutdown))
                    || status.is_disconnected();
            }
            // The daemon's command queue is full for now: it is draining it.
            Err(mdns_sd::Error::Again) if Instant::now() < until => std::thread::yield_now(),
            Err(mdns_sd::Error::DaemonShutdown) => return true,
            Err(_) => return false,
        }
    }
}

/// The service record of the Host `identity`: the PTR, SRV and TXT records,
/// and the A and AAAA records of `addresses`, or of every address of the
/// machine when none is given.
fn service_info(
    identity: &EndpointIdentity,
    hostname: &str,
    addresses: &[IpAddr],
    port: u16,
) -> Result<ServiceInfo, Error> {
    let host = local_hostname(hostname)?;
    let ttl = u32::try_from(TTL.as_secs()).expect("the service TTL is one minute");
    let instance = service_instance_name(identity)?;
    let mut info = ServiceInfo::new(
        SERVICE_TYPE,
        instance.as_str(),
        &host,
        addresses,
        port,
        &txt_properties(identity)[..],
    )?;
    info.set_host_ttl(ttl)?;
    info.set_other_ttl(ttl)?;
    Ok(if addresses.is_empty() {
        info.enable_addr_auto()
    } else {
        info
    })
}

/// Announces a Network MIDI 2.0 Host on the local network until it is dropped. It publishes the
/// Host's name, addresses and port so that a [`Browser`] on the network can find it (DNS-SD over
/// mDNS, M2-124 section 4), under [`SERVICE_TYPE`] with the TXT keys of [`txt_properties`].
/// Dropping it withdraws the announcement. Each record is valid for one minute, so if the program
/// ends without dropping the advertisement other devices forget the Host within a minute.
///
/// `Advertisement` is `Send` and `Sync`.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertisement {
    /// Advertises the Host described by `identity`, which listens on `port`.
    ///
    /// `hostname` is the mDNS name it is published under. `addresses` are the IP addresses to
    /// publish; if the slice is empty, every address of this computer is published and kept up to
    /// date as the addresses change.
    ///
    /// # Errors
    ///
    /// [`Error::Hostname`] for a hostname that is not ASCII (a DNS name of the SRV record),
    /// [`Error::ServiceInstanceName`] when the identity's service instance
    /// name is longer than a DNS label, and
    /// [`Error::Mdns`] when the daemon cannot start or publish.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi::EndpointIdentity;
    /// use tutti_network_midi_udp::mdns::Advertisement;
    ///
    /// // Advertise a Host that listens on port 5673, at every address of this computer.
    /// let identity = EndpointIdentity::new("Studio", "HOST-1")?;
    /// let advertisement = Advertisement::new(&identity, "studio", &[], 5673)?;
    /// // Dropping it withdraws the advertisement.
    /// drop(advertisement);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(
        identity: &EndpointIdentity,
        hostname: &str,
        addresses: &[IpAddr],
        port: u16,
    ) -> Result<Self, Error> {
        let info = service_info(identity, hostname, addresses, port)?;
        let daemon = ServiceDaemon::new()?;
        let fullname = info.get_fullname().to_owned();
        if let Err(error) = daemon.register(info) {
            stop(&daemon);
            return Err(error.into());
        }
        Ok(Self { daemon, fullname })
    }
}

impl std::fmt::Debug for Advertisement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Advertisement")
            .field("fullname", &self.fullname)
            .finish_non_exhaustive()
    }
}

impl Drop for Advertisement {
    /// Withdraws the advertisement and stops its mDNS daemon, waiting up to one second for the daemon
    /// to report that it has stopped, so that the goodbye (RFC 6762 section 10.1) has been sent when
    /// the drop returns, before a process that exits next. A daemon that does not report within the
    /// second is left to end on its own.
    fn drop(&mut self) {
        // Unpublish so neighbours drop the entry now. A daemon that stops withdraws what it still
        // has, so a command the queue has no room for loses nothing.
        let _ = self.daemon.unregister(&self.fullname);
        stop(&self.daemon);
    }
}

/// A Host discovered on the network: who it is and where to reach it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FoundHost {
    /// The mDNS name of the service. A later [`HostEvent::Removed`] carries the same name; use it
    /// to match them.
    pub fullname: String,
    /// The Host's Endpoint Name and Product Instance Id, read from its TXT record.
    pub identity: EndpointIdentity,
    /// The Host's socket addresses (IP address and port), sorted; connect to any of them with
    /// [`NetworkLink::connect`](crate::NetworkLink::connect).
    pub addresses: Vec<SocketAddr>,
}

impl TryFrom<&ResolvedService> for FoundHost {
    type Error = Error;

    /// Reads a Host from a service the `mdns-sd` library has resolved. An IPv6 address keeps the
    /// scope id (the interface index) that the library reports, so a link-local address such as
    /// `fe80::1%3` reaches the interface it was found on.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if a TXT key is missing or invalid and
    /// [`Error::NoAddress`] if the service lists no address.
    fn try_from(service: &ResolvedService) -> Result<Self, Error> {
        let identity = read_txt(|key| service.get_property_val(key).flatten())?;
        let mut addresses: Vec<SocketAddr> = service
            .get_addresses()
            .iter()
            .map(|ip| socket_addr(ip, service.get_port()))
            .collect();
        if addresses.is_empty() {
            return Err(Error::NoAddress);
        }
        addresses.sort();
        Ok(Self {
            fullname: service.get_fullname().to_owned(),
            identity,
            addresses,
        })
    }
}

/// The socket address of `ip` at `port`. A link-local IPv6 address takes the scope id of the
/// interface it was found on; any other address has none.
fn socket_addr(ip: &ScopedIp, port: u16) -> SocketAddr {
    match ip {
        ScopedIp::V6(v6) if v6.addr().is_unicast_link_local() => {
            SocketAddr::V6(SocketAddrV6::new(*v6.addr(), port, 0, v6.scope_id().index))
        }
        other => SocketAddr::new(other.to_ip_addr(), port),
    }
}

/// What a [`Browser`] found out about the Hosts on the network.
#[derive(Clone, Debug)]
pub enum HostEvent {
    /// A Host appeared, or its record changed.
    Found(FoundHost),
    /// A Host went away.
    Removed {
        /// The service instance's full name, as in [`FoundHost::fullname`].
        fullname: String,
    },
    /// A service of the Network MIDI 2.0 type was found, but its record does not describe a usable
    /// Host.
    Refused {
        /// The service instance's full name.
        fullname: String,
        /// Why the record does not describe a usable Host, for example [`Error::NoAddress`] or
        /// [`Error::Discovery`].
        error: Error,
    },
}

/// How many Host events a [`Browser`] keeps for [`next_event`](Browser::next_event) unless
/// [`Builder::event_capacity`] says otherwise.
const DEFAULT_EVENT_CAPACITY: usize = 4096;

/// The name of the thread a [`Browser`] starts.
const THREAD_NAME: &str = "tutti-network-midi-udp-mdns";

/// Chooses the settings of a [`Browser`] before it exists, then starts it with
/// [`browse`](Self::browse).
///
/// Like [`crate::Builder`] for links: [`new`](Self::new), setters, then [`browse`](Self::browse).
/// [`Browser::new`] uses the defaults.
///
/// # Examples
///
/// A browser that wakes a thread when a Host event is waiting:
///
/// ```no_run
/// use std::sync::mpsc;
/// use tutti_network_midi_udp::mdns::Builder;
///
/// let (wake, woken) = mpsc::sync_channel(1);
/// let browser = Builder::new()
///     .notify(move || {
///         let _ = wake.try_send(());
///     })
///     .browse()?;
/// woken.recv()?;
/// while let Some(event) = browser.next_event() {
///     println!("{event:?}");
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Builder {
    notify: Option<Notify>,
    event_capacity: usize,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    /// Creates a builder with every setting at its default.
    #[must_use]
    pub fn new() -> Self {
        Self {
            notify: None,
            event_capacity: DEFAULT_EVENT_CAPACITY,
        }
    }

    /// Sets how many Host events the browser keeps for [`Browser::next_event`]; an event that
    /// finds the queue full is discarded and counted in [`Browser::losses`]. Zero is refused where
    /// the browser is started.
    ///
    /// The default is 4096, as [`crate::Builder::event_capacity`].
    #[must_use]
    pub fn event_capacity(mut self, events: usize) -> Self {
        self.event_capacity = events;
        self
    }

    /// Sets a hook the browser's thread calls, with no payload, after a Host event was queued, and
    /// when the thread ends ([`Browser::error`]). It tells the application to call
    /// [`Browser::next_event`] until it returns `None`.
    ///
    /// The hook runs on the browser's thread, with no lock taken, so it may call the browser. It
    /// must not block: wake a thread, signal a channel or set a flag in it. A panic in it ends
    /// the thread, which [`Browser::error`] reports as [`Error::Panicked`].
    ///
    /// By default there is no hook and the application polls.
    #[must_use]
    pub fn notify(mut self, notify: impl Fn() + Send + Sync + 'static) -> Self {
        self.notify = Some(Notify(Arc::new(notify)));
        self
    }

    /// Starts searching for Hosts and the thread that reads what the daemon finds.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] if the event capacity is zero, [`Error::Mdns`] if the mDNS daemon
    /// cannot start, and [`Error::Thread`] if the browser's thread cannot start.
    pub fn browse(self) -> Result<Browser, Error> {
        if self.event_capacity == 0 {
            return Err(Error::invalid("event_capacity", "at least 1"));
        }
        let daemon = ServiceDaemon::new()?;
        let events = match daemon.browse(SERVICE_TYPE) {
            Ok(events) => events,
            Err(error) => {
                stop(&daemon);
                return Err(error.into());
            }
        };
        let shared = Arc::new(Shared {
            hosts: ArrayQueue::new(self.event_capacity),
            hosts_lost: SharedCounter::new(),
            state: Mutex::new(State {
                failed: None,
                closing: false,
            }),
            notify: self.notify,
        });
        let thread = spawn_pump(move || events.recv().ok(), Arc::clone(&shared));
        match thread {
            Ok(thread) => Ok(Browser {
                daemon,
                shared,
                thread: Some(thread),
            }),
            Err(error) => {
                stop(&daemon);
                Err(Error::thread(error))
            }
        }
    }
}

/// What a [`Browser`] and its thread share.
struct Shared {
    /// The Host events not yet read, oldest first: a queue whose room was taken when the browser
    /// was made. A Host event that finds it full is dropped and counted in `hosts_lost`.
    hosts: ArrayQueue<HostEvent>,
    /// The Host events dropped because `hosts` was full: cumulative, never reset on read.
    hosts_lost: SharedCounter<Losses>,
    state: Mutex<State>,
    notify: Option<Notify>,
}

/// What the lock guards.
struct State {
    /// What ended the thread.
    failed: Option<Error>,
    /// Set by `Drop`: the thread ends without recording an error or calling the hook.
    closing: bool,
}

impl Shared {
    /// Queues `host`, or counts it lost when the queue is full.
    fn push(&self, host: HostEvent) {
        if self.hosts.push(host).is_err() {
            self.hosts_lost.add(Losses::lost(1));
        }
    }

    /// Calls the application's hook, if any. Never called with the lock taken.
    fn notify(&self) {
        if let Some(Notify(notify)) = &self.notify {
            notify();
        }
    }

    /// Records that the thread ended with `error`; returns whether the hook is to be called (not
    /// when the browser is being dropped).
    fn end(&self, error: Error) -> bool {
        let mut state = self.state.lock();
        if state.closing {
            return false;
        }
        state.failed = Some(error);
        true
    }
}

/// Starts the thread that queues what `recv` yields until it answers `None`, and then records the
/// end of the thread and calls the hook. A panic of the pump or of the hook is
/// [`Error::Panicked`].
fn spawn_pump(
    recv: impl FnMut() -> Option<ServiceEvent> + Send + 'static,
    shared: Arc<Shared>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || {
            let ended = match catch(|| pump(recv, &shared)) {
                Ok(()) => Error::Mdns(mdns_sd::Error::DaemonShutdown),
                Err(_) => Error::Panicked,
            };
            if shared.end(ended) {
                // The hook is the application's: a panic in it ends nothing more.
                let _ = catch(|| shared.notify());
            }
        })
}

/// The thread's body: queues the Host events of what `recv` yields and calls the hook after each,
/// until `recv` answers `None` (the daemon stopped).
fn pump(mut recv: impl FnMut() -> Option<ServiceEvent>, shared: &Shared) {
    while let Some(event) = recv() {
        if let Some(host) = host_event(event) {
            shared.push(host);
            shared.notify();
        }
    }
}

/// Searches the local network for Network MIDI 2.0 Hosts for as long as the value exists.
///
/// [`next_event`](Self::next_event) returns what has been found, as [`HostEvent`]s: `Found` when
/// a Host appears or changes, `Removed` when it goes away. It never waits; [`Builder::notify`]
/// sets a hook that says an event may be waiting. The browser starts one thread, named
/// `tutti-network-midi-udp-mdns`, that reads the mDNS daemon's answers; dropping the browser stops
/// the daemon and joins the thread (a daemon that has not stopped within one second is not waited
/// for).
///
/// If the mDNS daemon stops on its own, the thread ends, the hook is called and
/// [`error`](Self::error) returns [`Error::Mdns`] (or [`Error::Panicked`] if the thread
/// panicked); `next_event` then returns what was queued before and `None` after.
///
/// `Browser` is `Send` and `Sync`: the methods take `&self`.
///
/// # Examples
///
/// ```no_run
/// use tutti_network_midi_udp::mdns::{Browser, HostEvent};
///
/// let browser = Browser::new()?;
/// // Hosts arrive as they answer; read what has arrived so far without waiting.
/// while let Some(event) = browser.next_event() {
///     if let HostEvent::Found(host) = event {
///         println!("{:?} at {:?}", host.identity, host.addresses);
///     }
/// }
/// # Ok::<(), tutti_network_midi_udp::Error>(())
/// ```
pub struct Browser {
    daemon: ServiceDaemon,
    shared: Arc<Shared>,
    /// The thread, until `Drop` joins it.
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Browser {
    /// Starts searching, with the defaults of a [`Builder`]. Events arrive as Hosts answer.
    ///
    /// # Errors
    ///
    /// [`Error::Mdns`] if the daemon cannot start, and [`Error::Thread`] if the browser's thread
    /// cannot start.
    pub fn new() -> Result<Self, Error> {
        Builder::new().browse()
    }

    /// Removes and returns the next [`HostEvent`] that has arrived, oldest first, or `None` if
    /// there is none. It never waits; [`Builder::notify`] says when to call it.
    pub fn next_event(&self) -> Option<HostEvent> {
        self.shared.hosts.pop()
    }

    /// Returns how many Host events were discarded because the queue was full when they arrived
    /// ([`Builder::event_capacity`]). The count only grows.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.shared.hosts_lost.get()
    }

    /// Returns why the browser stopped looking for Hosts, or `None` while it runs:
    /// [`Error::Mdns`] if the mDNS service stopped, [`Error::Panicked`] if the thread or the
    /// [`Builder::notify`] hook panicked. The hook is called when it happens.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn demo(browser: tutti_network_midi_udp::mdns::Browser) {
    /// if let Some(error) = browser.error() {
    ///     eprintln!("{error}");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.shared.state.lock().failed.clone()
    }
}

/// What a daemon event says about Hosts: `None` for the ones that say nothing
/// of them (a search starting or stopping, a service seen but not yet resolved).
fn host_event(event: ServiceEvent) -> Option<HostEvent> {
    match event {
        ServiceEvent::ServiceResolved(service) => Some(match FoundHost::try_from(&*service) {
            Ok(host) => HostEvent::Found(host),
            Err(error) => HostEvent::Refused {
                fullname: service.get_fullname().to_owned(),
                error,
            },
        }),
        ServiceEvent::ServiceRemoved(_, fullname) => Some(HostEvent::Removed { fullname }),
        _ => None,
    }
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser").finish_non_exhaustive()
    }
}

impl Drop for Browser {
    /// Stops the daemon, which ends the thread's reads, and joins the thread; a drop from inside
    /// the [`Builder::notify`] hook does not join the thread it runs on. A daemon that is already
    /// gone has nothing left to stop. A daemon that has not reported that it stopped within one
    /// second is not waited for: the thread is left to end when the daemon does, and is not joined.
    fn drop(&mut self) {
        self.shared.state.lock().closing = true;
        let stopped = stop(&self.daemon);
        // A daemon that did not stop keeps the thread reading: leave it, not join it.
        if let Some(thread) = self.thread.take()
            && stopped
        {
            join_unless_current(thread);
        }
    }
}

#[cfg(test)]
mod tests;
