//! Publishes and finds Network MIDI 2.0 Hosts on the local network with DNS-SD over mDNS
//! (M2-124 4), so a Client does not need to be told a Host's address.
//!
//! An [`Advertisement`] makes your Host visible; a [`Browser`] reports the Hosts others advertise
//! as [`HostEvent`]s, which [`Browser::next_event`] returns and a [`Builder::notify`] hook
//! announces. What the records contain (service type, TXT keys, name and lifetime) is defined by
//! `tutti-network-midi`; this module hands them to the `mdns-sd` crate and reads them back.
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

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use tutti_network_midi::EndpointIdentity;
use tutti_network_midi::discovery::{
    SERVICE_TYPE, TTL, local_hostname, read_txt, service_instance_name, txt_properties,
};

use tutti_rt_lock::Mutex;
use tutti_rt_panic::{Fuse, Fused};
use tutti_units::Losses;

use crate::Error;
use crate::queue::Queue;
use crate::udp::Notify;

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

/// Makes a Host discoverable on the local network for as long as the value exists.
///
/// Dropping it withdraws the advertisement. The records follow M2-124 section 4: the PTR and SRV
/// under [`SERVICE_TYPE`], the TXT keys of [`txt_properties`] and the A and AAAA records of the
/// addresses given. Each record is valid for one minute, so if the program ends without dropping
/// the advertisement other devices forget the Host within a minute.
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
        daemon.register(info)?;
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
    fn drop(&mut self) {
        // Unpublish so neighbours drop the entry now, then stop the daemon. A
        // daemon that is already gone has nothing left to tell.
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// A Host discovered on the network: who it is and where to reach it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundHost {
    /// The mDNS name of the service. A later [`HostEvent::Removed`] carries the same name; use it
    /// to match them.
    pub fullname: String,
    /// The Host's Endpoint Name and Product Instance Id, read from its TXT record.
    pub identity: EndpointIdentity,
    /// The socket addresses (IP address and port) to which you can send an Invitation, sorted.
    pub addresses: Vec<SocketAddr>,
}

impl FoundHost {
    /// Builds a `FoundHost` from a service the `mdns-sd` library has resolved.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if a TXT key is missing or invalid and
    /// [`Error::NoAddress`] if the service lists no address.
    pub fn from_service(service: &ResolvedService) -> Result<Self, Error> {
        let identity = read_txt(|key| service.get_property_val(key).flatten())?;
        let mut addresses: Vec<SocketAddr> = service
            .get_addresses()
            .iter()
            .map(|ip| SocketAddr::new(ip.to_ip_addr(), service.get_port()))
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

/// What a [`Browser`] found out about the Hosts on the network.
#[derive(Debug)]
pub enum HostEvent {
    /// A Host appeared, or its record changed.
    Found(FoundHost),
    /// A Host went away.
    Removed {
        /// The service instance's full name, as in [`FoundHost::fullname`].
        fullname: String,
    },
    /// A service of the Network MIDI 2.0 type whose records do not describe a Host.
    Refused {
        /// The service instance's full name.
        fullname: String,
        /// What is wrong.
        error: Error,
    },
}

/// How many Host events a [`Browser`] keeps for [`next_event`](Browser::next_event) unless
/// [`Builder::event_capacity`] says otherwise.
const DEFAULT_EVENT_CAPACITY: usize = 4096;

/// The name of the thread a [`Browser`] starts.
const THREAD_NAME: &str = "tutti-network-midi-udp-mdns";

/// How many times a dropped [`Browser`] asks a busy daemon to stop before it gives up joining.
const SHUTDOWN_ATTEMPTS: usize = 100;

/// Chooses the figures of a [`Browser`] before it exists, then starts it with
/// [`browse`](Self::browse).
///
/// In the shape of [`crate::Builder`]: [`new`](Self::new), one chained method per figure, then the
/// finishing call. [`Browser::new`] uses the defaults.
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
    /// Creates a builder with every figure at its default.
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
    /// The hook runs on the browser's thread, with no lock held, so it may call the browser. It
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
        let events = daemon.browse(SERVICE_TYPE)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                hosts: Queue::new(self.event_capacity),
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
                let _ = daemon.shutdown();
                Err(Error::thread(error))
            }
        }
    }
}

/// What a [`Browser`] and its thread share.
struct Shared {
    state: Mutex<State>,
    notify: Option<Notify>,
}

/// What the lock guards.
struct State {
    /// The Host events not yet read, oldest first: a queue whose room was taken when the browser
    /// was made. A Host event is never protected, so one that finds it full is dropped and counted.
    hosts: Queue<HostEvent>,
    /// What ended the thread.
    failed: Option<Error>,
    /// Set by `Drop`: the thread ends without recording an error or calling the hook.
    closing: bool,
}

impl Shared {
    /// Queues `host`, or counts it lost when the queue is full.
    fn push(&self, host: HostEvent) {
        self.state.lock().hosts.push(host, |_| false);
    }

    /// Calls the application's hook, if any. Never called with the lock held.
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
            let ended = match Fuse::new().run(|| pump(recv, &shared)) {
                Fused::Ran(()) => Error::Mdns(mdns_sd::Error::DaemonShutdown),
                Fused::Panicked | Fused::Skipped => Error::Panicked,
            };
            if shared.end(ended) {
                // The hook is the application's: a panic in it ends nothing more.
                let _ = Fuse::new().run(|| shared.notify());
            }
        })
}

/// Joins `thread`, unless this is the thread itself (a `Browser` dropped from inside its own
/// hook), which cannot wait for its own end.
fn join_unless_current(thread: std::thread::JoinHandle<()>) {
    if thread.thread().id() != std::thread::current().id() {
        let _ = thread.join();
    }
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
/// the daemon and joins the thread (a daemon that keeps refusing to stop is not waited for).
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
        self.shared.state.lock().hosts.pop()
    }

    /// Returns how many events were discarded because the queue was full before you read them
    /// ([`Builder::event_capacity`]).
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.shared.state.lock().hosts.lost()
    }

    /// Returns what ended the browser's thread, if it ended: [`Error::Mdns`] when the daemon
    /// stopped, [`Error::Panicked`] when the thread or the hook panicked. The [`Builder::notify`]
    /// hook is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.shared.state.lock().failed.clone()
    }
}

/// What a daemon event says about Hosts: `None` for the ones that say nothing
/// of them (a search starting or stopping, a service seen but not yet resolved).
fn host_event(event: ServiceEvent) -> Option<HostEvent> {
    match event {
        ServiceEvent::ServiceResolved(service) => Some(match FoundHost::from_service(&service) {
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
    /// gone has nothing left to stop. A daemon that is still refusing the command after
    /// 100 attempts (its command queue stays full) is not waited for: the thread is left to end
    /// when the daemon does, and is not joined.
    fn drop(&mut self) {
        self.shared.state.lock().closing = true;
        let mut stopped = false;
        for _ in 0..SHUTDOWN_ATTEMPTS {
            match self.daemon.shutdown() {
                // The daemon's command queue is full for now: it is draining it.
                Err(mdns_sd::Error::Again) => std::thread::yield_now(),
                // Asked to stop, or already stopped: the thread's reads end either way.
                _ => {
                    stopped = true;
                    break;
                }
            }
        }
        // A daemon that never took the command keeps the thread reading: leave it, not join it.
        if let Some(thread) = self.thread.take()
            && stopped
        {
            join_unless_current(thread);
        }
    }
}

#[cfg(test)]
mod tests;
