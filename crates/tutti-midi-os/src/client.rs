//! [`Client`]: the process's connection to the operating system's MIDI service, and the state
//! its handles share.

use std::sync::{Arc, Weak};
use std::thread::JoinHandle;

use tutti_rt_lock::Mutex;
use tutti_rt_main_thread::MainThreadMarker;
use tutti_rt_panic::{Fuse, Fused};
use tutti_ump::Instant;
use tutti_ump::discovery::Endpoint;
use tutti_ump::tutti_units::Losses;

use crate::builder::Settings;
use crate::input::InputState;
use crate::output::OutputState;
use crate::ports::PortTable;
use crate::queue::Queue;
use crate::time::Clock;
use crate::{
    Builder, Error, Event, Input, Output, Port, PortDirection, PortHandle, Published, backend,
};

/// Whether a client or a handle is closed, and why it ended if it ended on an error.
#[derive(Debug, Default)]
pub(crate) struct Status(Mutex<Ended>);

#[derive(Debug, Default)]
struct Ended {
    closed: bool,
    error: Option<Error>,
}

impl Status {
    pub(crate) fn is_closed(&self) -> bool {
        self.0.lock().closed
    }

    /// The first error that ended it.
    pub(crate) fn error(&self) -> Option<Error> {
        self.0.lock().error.clone()
    }

    /// Closes it. Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        !std::mem::replace(&mut self.0.lock().closed, true)
    }

    /// Ends it on `error`, which is kept if it is the first. Returns whether it was open.
    pub(crate) fn fail(&self, error: Error) -> bool {
        let mut ended = self.0.lock();
        ended.error.get_or_insert(error);
        !std::mem::replace(&mut ended.closed, true)
    }
}

/// What a client's handles and its thread share.
#[derive(Debug)]
pub(crate) struct Core {
    pub(crate) clock: Clock,
    pub(crate) settings: Settings,
    events: Queue<Event>,
    table: Mutex<PortTable>,
    pub(crate) status: Status,
    pub(crate) platform: backend::Platform,
    /// The handles of the ports that handles are open on, and the state of each handle: a port
    /// that goes away ends them.
    users: Mutex<Vec<(PortHandle, Weak<Status>)>>,
}

impl Core {
    fn new(clock: Clock, settings: Settings, platform: backend::Platform) -> Self {
        Self {
            clock,
            events: Queue::new(settings.event_capacity),
            settings,
            table: Mutex::new(PortTable::new()),
            status: Status::default(),
            platform,
            users: Mutex::new(Vec::new()),
        }
    }

    /// Notes that a handle with `status` is open on the port `handle`: when the port goes away,
    /// it ends with [`Error::NotFound`].
    pub(crate) fn watch_port(&self, handle: PortHandle, status: &Arc<Status>) {
        let mut users = self.users.lock();
        users.retain(|(_, user)| user.strong_count() > 0);
        users.push((handle, Arc::downgrade(status)));
    }

    /// Calls the application's hook, if there is one. The caller holds no lock of this crate.
    pub(crate) fn notify(&self) {
        if let Some(notify) = &self.settings.notify {
            notify.call();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.status.is_closed()
    }

    /// Closes the client and wakes its thread. Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        let was_open = self.status.close();
        self.platform.wake();
        was_open
    }

    /// Ends the client on `error` (its first), then calls the hook. A hook that panics ends
    /// nothing more.
    pub(crate) fn fail(&self, error: Error) {
        self.status.fail(error);
        let _ = Fuse::new().run(|| self.notify());
    }

    /// The body of every thread this crate starts: a failure or a panic ends the client.
    pub(crate) fn run_thread(&self, body: impl FnOnce() -> Result<(), Error>) {
        match Fuse::new().run(body) {
            Fused::Ran(Ok(())) => {}
            Fused::Ran(Err(error)) => self.fail(error),
            Fused::Panicked | Fused::Skipped => self.fail(Error::Panicked),
        }
    }

    /// Makes `present` (the whole list of one look) the kept list, and queues the events that say
    /// what changed, then `Ready` if this is the first complete listing. Returns whether any event
    /// was queued; the caller then calls the hook, with no lock held.
    ///
    /// `departed` names the handles whose port has a new occupant though the look shows an
    /// identical one: they are reported `Gone` and `Present` again.
    pub(crate) fn list(&self, present: Vec<Port>, departed: impl Fn(PortHandle) -> bool) -> bool {
        let mut table = self.table.lock();
        let mut events = table.update(present, departed);
        events.extend(table.finish_listing());
        let queued = !events.is_empty();
        // The kept list is updated: a reader that sees an event sees the list that goes with it.
        for event in events {
            if let Event::Gone(handle) = &event {
                self.end_users(*handle);
            }
            self.events.push(event);
        }
        queued
    }

    /// Ends the handles that are open on the port `handle`, which is gone.
    fn end_users(&self, handle: PortHandle) {
        let mut users = self.users.lock();
        users.retain(|(_, user)| user.strong_count() > 0);
        for (_, user) in users.iter().filter(|(user, _)| *user == handle) {
            if let Some(status) = user.upgrade() {
                status.fail(Error::NotFound(handle));
            }
        }
        users.retain(|(user, _)| *user != handle);
    }

    /// The listed port `handle` that allows `direction`.
    fn port(&self, handle: PortHandle, direction: PortDirection) -> Result<Port, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let table = self.table.lock();
        if !table.is_ready() {
            return Err(Error::NotReady);
        }
        let port = table.get(handle).ok_or(Error::NotFound(handle))?;
        let allowed = match direction {
            PortDirection::Input => port.direction.is_input(),
            _ => port.direction.is_output(),
        };
        if allowed {
            Ok(port)
        } else {
            Err(Error::WrongDirection {
                handle,
                needed: direction,
            })
        }
    }
}

/// The owner of the thread: the last of a client and its handles to drop stops it and joins it.
#[derive(Debug)]
pub(crate) struct Owner {
    pub(crate) core: Arc<Core>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Owner {
    /// Closes the client, then stops its thread and joins it. It does nothing the second time,
    /// and does not join the thread it is called on.
    fn end(&self) {
        self.core.close();
        let thread = self.thread.lock().take();
        if let Some(thread) = thread
            && thread.thread().id() != std::thread::current().id()
        {
            // A panic of the thread was contained and recorded as the client's error.
            let _ = thread.join();
        }
    }
}

impl Drop for Owner {
    /// Stops the thread and joins it, without waiting on the operating system.
    fn drop(&mut self) {
        self.end();
    }
}

/// The process's connection to the operating system's MIDI service: it lists the ports the
/// system offers, reports ports that appear or vanish, opens ports for input and output, and
/// publishes a virtual Endpoint where the system can.
///
/// [`Client::open`] makes one with the defaults of a [`Builder`]; use the builder to choose a
/// setting. Opening returns at once. Where the system needs a thread to wait (ALSA's poll,
/// Core MIDI's run loop, WinMM's list and timed sends), the client starts one, named
/// `tutti-midi-os`, and owns it: [`close`](Self::close), and dropping the last of the client and
/// its [`Input`], [`Output`] and [`Published`] handles, stop it and join it. Nothing about the
/// thread is in the API. Read what happens with [`next_event`](Self::next_event), which never
/// waits; [`Builder::notify`] sets a hook that says an event may be waiting.
///
/// Every handle keeps the client's shared state, so it outlives the `Client` value.
///
/// # Thread safety
///
/// `Client` is `Send` and `Sync`.
///
/// # Time
///
/// A client's clock ([`now`](Self::now)) counts microseconds from the moment the client was
/// opened: one client, one origin. [`Arrival::at`](crate::Arrival::at), the `at` of
/// [`Output::send_at`] and `now` are instants of it. Instants of two clients, or of a client
/// and a `tutti-network-midi-udp` link, do not compare.
///
/// # Examples
///
/// List the ports, then read the changes as they come:
///
/// ```no_run
/// use tutti_midi_os::{Client, Event};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = Client::open()?;
/// loop {
///     while let Some(event) = client.next_event() {
///         match event {
///             Event::Ready => println!("{} ports", client.ports().len()),
///             Event::Present(port) => println!("present: {} ({:?})", port.name, port.direction),
///             Event::Gone(handle) => println!("gone: {}", u64::from(handle)),
///             _ => {}
///         }
///     }
///     std::thread::sleep(std::time::Duration::from_millis(100));
/// }
/// # }
/// ```
#[derive(Debug)]
pub struct Client {
    owner: Arc<Owner>,
}

impl Client {
    /// Opens a client with the defaults of a [`Builder`]: `Builder::new().open()`.
    ///
    /// # Errors
    ///
    /// As [`Builder::open`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// let client = tutti_midi_os::Client::open()?;
    /// // The ports are listed once `Event::Ready` has been read from `next_event`.
    /// println!("{} ports so far", client.ports().len());
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    pub fn open() -> Result<Self, Error> {
        Builder::new().open()
    }

    /// Opens the client the settings describe, and starts its thread where the system needs one.
    pub(crate) fn start(settings: Settings) -> Result<Self, Error> {
        let clock = Clock::new();
        let (platform, parts) = backend::open(&settings)?;
        let core = Arc::new(Core::new(clock, settings, platform));
        let thread = backend::spawn(Arc::clone(&core), parts)?;
        Ok(Self {
            owner: Arc::new(Owner {
                core,
                thread: Mutex::new(thread),
            }),
        })
    }

    /// The ports the system offers, as the events have reported them so far: the list the thread
    /// keeps, not a question to the system. It is the same fact [`next_event`](Self::next_event)
    /// reports, and is empty until the first listing is complete ([`Event::Ready`]).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), tutti_midi_os::Error> {
    /// let client = tutti_midi_os::Client::open()?;
    /// # std::thread::sleep(std::time::Duration::from_millis(200));
    /// for port in client.ports().iter().filter(|port| port.direction.is_output()) {
    ///     println!("{}", port.name);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn ports(&self) -> Vec<Port> {
        self.owner.core.table.lock().ports()
    }

    /// Removes and returns the oldest [`Event`], or `None` if there is none. It never waits;
    /// [`Builder::notify`] says when to call it again.
    ///
    /// If events arrive faster than they are read, the excess is discarded and counted in
    /// [`losses`](Self::losses).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), tutti_midi_os::Error> {
    /// let client = tutti_midi_os::Client::open()?;
    /// # std::thread::sleep(std::time::Duration::from_millis(200));
    /// while let Some(event) = client.next_event() {
    ///     println!("{event:?}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Event> {
        self.owner.core.events.pop()
    }

    /// Opens `port` for input. `port` is a [`PortHandle`], a `&Port`, or the handle's number.
    ///
    /// The input is opened in the protocol the port is in ([`Port::protocol`]), so the system
    /// converts nothing and an application that negotiates another protocol opens again.
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed, and [`Error::NotReady`] before
    ///   [`Event::Ready`].
    /// - [`Error::NotFound`] for a handle that is not listed: a stale handle never opens another
    ///   device.
    /// - [`Error::WrongDirection`] if the port does not allow input.
    /// - [`Error::ResourceBusy`] if another application holds the port, and [`Error::Os`] for a
    ///   call of the system that failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = tutti_midi_os::Client::open()?;
    /// # std::thread::sleep(std::time::Duration::from_millis(200));
    /// let port = client.ports().into_iter().find(|port| port.direction.is_input()).unwrap();
    /// let input = client.open_input(&port)?;
    /// while let Some(arrival) = input.next_event() {
    ///     println!("{:?}", arrival.ump);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_input(&self, port: impl Into<PortHandle>) -> Result<Input, Error> {
        let core = &self.owner.core;
        let port = core.port(port.into(), PortDirection::Input)?;
        let state = Arc::new(InputState::new(
            port.handle,
            port.protocol,
            core.settings.event_capacity,
            Arc::new(Status::default()),
        ));
        let backend = backend::open_input(core, &port, &state)?;
        Ok(Input::new(Arc::clone(&self.owner), state, backend))
    }

    /// Opens `port` for output. `port` is a [`PortHandle`], a `&Port`, or the handle's number.
    ///
    /// The output is opened for the protocol the port is in ([`Port::protocol`]): a packet with
    /// no MIDI 1.0 form is refused by a MIDI 1.0 output (see [`Output::send`]).
    ///
    /// # Errors
    ///
    /// As [`open_input`](Self::open_input), with [`Error::WrongDirection`] if the port does not
    /// allow output.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::tutti_ump::Ump;
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = tutti_midi_os::Client::open()?;
    /// # std::thread::sleep(std::time::Duration::from_millis(200));
    /// let port = client.ports().into_iter().find(|port| port.direction.is_output()).unwrap();
    /// let output = client.open_output(&port)?;
    /// // MIDI 1.0 Note On, channel 1, key 60, velocity 100 (M2-104 section 7.3).
    /// output.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_output(&self, port: impl Into<PortHandle>) -> Result<Output, Error> {
        let core = &self.owner.core;
        let port = core.port(port.into(), PortDirection::Output)?;
        let state = Arc::new(OutputState::new(
            port.handle,
            port.protocol,
            Arc::new(Status::default()),
        ));
        let backend = backend::open_output(core, &port, &state)?;
        Ok(Output::new(Arc::clone(&self.owner), state, backend))
    }

    /// Publishes a virtual UMP Endpoint other applications see as a port: they read what
    /// [`Published::send`] writes, and what they write arrives at [`Published::next_event`].
    /// `main` proves the call is on the main thread, which macOS 15 needs and every other
    /// target takes for the same shape.
    ///
    /// The Endpoint is removed from the system when the [`Published`] is closed or dropped.
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed.
    /// - [`Error::Unsupported`] where the system has no virtual Endpoint: Windows, the web, and
    ///   ALSA older than alsa-lib 1.2.13.
    /// - [`Error::Os`] for a call of the system that failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
    /// use tutti_midi_os::tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
    /// use tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let main = MainThreadMarker::new().expect("called on the main thread");
    /// let endpoint = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
    ///     .name(EndpointName::new("My Synth")?)
    ///     .build()?;
    /// let client = tutti_midi_os::Client::open()?;
    /// let published = client.publish(main, &endpoint)?;
    /// while let Some(arrival) = published.next_event() {
    ///     println!("{:?}", arrival.ump);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn publish(&self, main: MainThreadMarker, endpoint: &Endpoint) -> Result<Published, Error> {
        let core = &self.owner.core;
        if core.is_closed() {
            return Err(Error::Closed);
        }
        Published::open(&self.owner, main, endpoint)
    }

    /// The client's current time, an instant of its clock (see the type's "Time" section).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), tutti_midi_os::Error> {
    /// let client = tutti_midi_os::Client::open()?;
    /// let at = client.now() + std::time::Duration::from_millis(10);
    /// assert!(at > client.now() || at == client.now());
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn now(&self) -> Instant {
        self.owner.core.clock.now()
    }

    /// The events lost because the queue was full before they were read: cumulative, never
    /// reset on read.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.owner.core.events.losses()
    }

    /// Whether the client is closed: [`close`](Self::close) was called, or the client ended on an
    /// error ([`error`](Self::error)).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.owner.core.is_closed()
    }

    /// The error that ended the client, if one did: the system's service stopped, access was
    /// denied, the thread panicked. The [`Builder::notify`] hook is called when it happens, and
    /// every handle then reads closed. The error is a clone: it keeps its source.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.owner.core.status.error()
    }

    /// Closes every handle of the client (each then reads [`Error::Closed`]), stops the thread
    /// and joins it. It does not wait on a reply of the system. Closing a client that is
    /// closed does nothing, and called from the [`Builder::notify`] hook it does not join the
    /// thread it runs on.
    ///
    /// Dropping the last of the client and its handles does the same.
    pub fn close(&self) {
        self.owner.end();
    }
}

#[cfg(test)]
mod tests;
