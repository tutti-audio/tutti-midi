//! [`Client`]: the process's connection to the operating system's MIDI service.

use std::any::Any;
use std::sync::Arc;

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::Instant;
use tutti_ump::discovery::Endpoint;
use tutti_ump::tutti_units::Losses;

use crate::core::{Core, Owner};
use crate::custom::{
    ClientInterface, Context, InputSink, OpenInput, OpenOutput, OutputSink, Settings,
};
use crate::input_state::InputState;
use crate::notify::Notify;
use crate::output_state::OutputState;
use crate::packet_filter::PacketFilter;
use crate::status::Status;
use crate::{
    Backend, Builder, Capabilities, Error, Event, Input, Output, Port, PortDirection, PortId,
    VirtualEndpoint, backend,
};
use tutti_midi_time::Clock;

/// A connection to the operating system's MIDI service.
///
/// A `Client` lists the MIDI ports, reports ports that appear or disappear, opens a port for
/// input ([`Input`]) or output ([`Output`]), and publishes a virtual UMP Endpoint
/// ([`VirtualEndpoint`]). Make one with [`Client::open`], or with a [`Builder`] to change a
/// setting.
///
/// Opening returns at once, and the first listing of ports is complete at [`Event::Ready`].
/// [`next_event`](Self::next_event), [`ports`](Self::ports) and the sends never wait.
/// [`Builder::notify`] sets a function that is called when an event may be waiting. Of the
/// methods only [`close`](Self::close) and, on Core MIDI, [`publish`](Self::publish) can block,
/// each for a bound the [`Builder`] sets.
///
/// Every [`Input`], [`Output`] and [`VirtualEndpoint`] opened from the client keeps the client's
/// shared state, so it outlives the `Client` value.
///
/// # Threads
///
/// Where the system needs a thread to wait (ALSA's poll, Core MIDI's run loop, WinMM's list and
/// timed sends), the client starts one, named `tutti-midi-os`, and owns it. Windows MIDI Services
/// starts two while its service starts and none after, since the system's threads deliver; Web
/// MIDI needs none. [`close`](Self::close), and dropping the last of the client and its handles,
/// stop and join the thread. Core MIDI's thread is the exception: it runs for the rest of the
/// process and is never joined.
///
/// Dropping the last of them waits for what the thread is doing, which can be a call of the
/// system's driver (WinMM's `midiOutShortMsg` may not return until the device has the message) or,
/// on Windows MIDI Services, the start of the service. The wait for a thread is at most
/// [`Builder::close_timeout`](crate::Builder::close_timeout): a call still in progress then is left
/// on its thread. Do not drop it on a thread that must not block, such as an audio callback.
///
/// # Thread safety
///
/// `Client` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where a browser's MIDI objects
/// cannot cross threads and it is neither.
///
/// # Time
///
/// A client's clock ([`now`](Self::now)) counts microseconds from the moment the client was
/// opened. [`Arrival::arrived_at`](crate::Arrival::arrived_at), the `at` of [`Output::send_at`] and `now` are
/// instants of it. A client has one origin, so instants of two clients, or of a client and a
/// `tutti-network-midi-udp` link, cannot be compared.
///
/// # Examples
///
/// List the ports, then read the changes as they come:
///
/// ```no_run
/// use std::sync::mpsc;
/// use tutti_midi_os::{Builder, Event};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let (wake, woken) = mpsc::sync_channel(1);
/// let client = Builder::new()
///     .notify(move || {
///         let _ = wake.try_send(());
///     })
///     .open()?;
/// loop {
///     while let Some(event) = client.next_event() {
///         match event {
///             Event::Ready => println!("{} ports", client.ports().len()),
///             Event::Present(port) => println!("present: {} ({:?})", port.name, port.direction),
///             Event::Gone(id) => println!("gone: {}", u64::from(id)),
///             _ => {}
///         }
///     }
///     if client.is_closed() {
///         break;
///     }
///     woken.recv()?;
/// }
/// # Ok(())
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

    /// Opens the client the settings describe: the custom backend `custom` makes, else the built-in
    /// one `backend` chooses, else the first of [`Backend::available`].
    pub(crate) fn start(
        settings: Settings,
        notify: Option<Notify>,
        backend: Option<Backend>,
        custom: Option<Box<crate::builder::CustomOpenFn>>,
    ) -> Result<Self, Error> {
        let core = Arc::new(Core::new(Clock::new(), settings, notify));
        let context = Context::new(Arc::clone(&core));
        let (interface, backend): (Arc<dyn ClientInterface>, _) = match custom {
            Some(open) => (open(context)?, None),
            None => {
                let backend = backend::chosen(backend, Backend::available())?;
                (backend::open(backend, context)?, Some(backend))
            }
        };
        Ok(Self {
            owner: Arc::new(Owner::new(core, interface, backend)),
        })
    }

    /// The ports the system offers now, as of the events you have read. This reads the client's own
    /// list and does not ask the system. It is empty until the first listing is complete
    /// ([`Event::Ready`]).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), tutti_midi_os::Error> {
    /// let client = tutti_midi_os::Client::open()?;
    /// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
    /// #     std::thread::yield_now();
    /// # }
    /// for port in client.ports().iter().filter(|port| port.direction.is_output()) {
    ///     println!("{}", port.name);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn ports(&self) -> Vec<Port> {
        self.owner.core.ports()
    }

    /// Removes and returns the oldest [`Event`], or `None` if there is none. Like
    /// [`std::sync::mpsc::Receiver::try_recv`], it never waits; [`Builder::notify`] says when to
    /// call it again.
    ///
    /// If events arrive faster than they are read, the excess is discarded and counted in
    /// [`losses`](Self::losses).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), tutti_midi_os::Error> {
    /// let client = tutti_midi_os::Client::open()?;
    /// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
    /// #     std::thread::yield_now();
    /// # }
    /// while let Some(event) = client.next_event() {
    ///     println!("{event:?}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Event> {
        self.owner.core.next_event()
    }

    /// Opens `port` for input. `port` is a [`PortId`], a `&Port`, or the id's number.
    ///
    /// The input is opened in the protocol the port is in ([`Port::protocol`]), so the system
    /// converts nothing and an application that negotiates another protocol opens again.
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed, and [`Error::NotReady`] before
    ///   [`Event::Ready`].
    /// - [`Error::NotFound`] for an id that is not listed: a stale id never opens another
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
    /// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
    /// #     std::thread::yield_now();
    /// # }
    /// let port = client.ports().into_iter().find(|port| port.direction.is_input()).unwrap();
    /// let input = client.open_input(&port)?;
    /// while let Some(arrival) = input.next_event() {
    ///     println!("{:?}", arrival.ump);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_input(&self, port: impl Into<PortId>) -> Result<Input, Error> {
        let core = &self.owner.core;
        let port = core.port(port.into(), PortDirection::Input)?;
        let state = Arc::new(InputState::new(
            core.settings.event_capacity,
            Arc::new(Status::default()),
            PacketFilter::new(port.protocol, self.capabilities().is_byte_stream()),
        ));
        // Before the backend connects: a report that removes the port while it does ends the
        // input.
        core.register_open(port.id, &state.status)?;
        let sink = InputSink::new(Arc::clone(core), Arc::clone(&state));
        let handle = self
            .owner
            .interface
            .open_input(OpenInput::new(&port, sink))
            .map_err(Error::into_backend_error)?;
        self.owner.release_input(&handle.0);
        // A close that came while the backend opened has let go of nothing it did not know of: the
        // handle is registered above, so it is released now, and the open is refused.
        if core.is_closed() {
            return Err(Error::Closed);
        }
        Ok(Input::new(
            Arc::clone(&self.owner),
            state,
            handle.0,
            port.id,
            port.protocol,
        ))
    }

    /// Opens `port` for output. `port` is a [`PortId`], a `&Port`, or the id's number.
    ///
    /// The output is opened for the protocol the port is in ([`Port::protocol`]): a packet its
    /// Protocol does not use is refused (see [`Output::send`]).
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
    /// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
    /// #     std::thread::yield_now();
    /// # }
    /// let port = client.ports().into_iter().find(|port| port.direction.is_output()).unwrap();
    /// let output = client.open_output(&port)?;
    /// // A MIDI 1.0 Channel Voice packet (message type 2) on group 0: Note On (status 0x9),
    /// // channel 1, key 0x3C, velocity 0x64 (M2-104 section 7.3).
    /// output.send(&[Ump::masked([0x2090_3C64, 0, 0, 0])])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_output(&self, port: impl Into<PortId>) -> Result<Output, Error> {
        let core = &self.owner.core;
        let port = core.port(port.into(), PortDirection::Output)?;
        let state = Arc::new(OutputState::new(Arc::new(Status::default())));
        core.register_open(port.id, &state.status)?;
        let sink = OutputSink::new(Arc::clone(core), Arc::clone(&state));
        let handle = self
            .owner
            .interface
            .open_output(OpenOutput::new(&port, sink))
            .map_err(Error::into_backend_error)?;
        self.owner.release_output(&handle.0);
        if core.is_closed() {
            return Err(Error::Closed);
        }
        Ok(Output::new(
            Arc::clone(&self.owner),
            state,
            handle.0,
            port.id,
            port.protocol,
        ))
    }

    /// Publishes a virtual UMP Endpoint that other applications see as a port: they read what
    /// [`VirtualEndpoint::send`] writes, and what they write arrives at
    /// [`VirtualEndpoint::next_event`].
    ///
    /// `main` is a [`MainThreadMarker`], which exists only on the main thread; get it with
    /// [`MainThreadMarker::new`]. Core MIDI needs the call on the main thread, and every other
    /// target takes the argument for the same signature.
    ///
    /// The Endpoint is removed from the system when the [`VirtualEndpoint`] is closed or dropped. It
    /// is neither `Send` nor `Sync`: it stays on this thread, and its
    /// [`sender`](VirtualEndpoint::sender) and [`receiver`](VirtualEndpoint::receiver) cross
    /// threads.
    ///
    /// On Core MIDI the call blocks, while the system refuses a step, for at most
    /// [`Builder::publish_timeout`](crate::Builder::publish_timeout).
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed.
    /// - [`Error::Unsupported`] where the system has no virtual Endpoint (Windows, the web).
    /// - [`Error::NotReady`] on Core MIDI if the process's Core MIDI client is not made.
    /// - [`Error::TimedOut`] on Core MIDI if the system keeps refusing a step for
    ///   [`Builder::publish_timeout`](crate::Builder::publish_timeout).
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
    pub fn publish(
        &self,
        main: MainThreadMarker,
        endpoint: &Endpoint,
    ) -> Result<VirtualEndpoint, Error> {
        let core = &self.owner.core;
        if core.is_closed() {
            return Err(Error::Closed);
        }
        VirtualEndpoint::open(&self.owner, main, endpoint)
    }

    /// The client's current time, an instant of its clock (see the type's "Time" section).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> Result<(), tutti_midi_os::Error> {
    /// let client = tutti_midi_os::Client::open()?;
    /// // 10 milliseconds from now, for `Output::send_at`.
    /// let at = client.now() + std::time::Duration::from_millis(10);
    /// println!("{} us", at.as_micros());
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn now(&self) -> Instant {
        self.owner.core.clock.now()
    }

    /// The events lost because the queue was full before they were read. The count is cumulative
    /// and is not reset by reading it.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.owner.core.event_losses()
    }

    /// Whether the client is closed: [`close`](Self::close) was called, or the client ended with
    /// an error ([`error`](Self::error)).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.owner.core.is_closed()
    }

    /// The error that ended the client, if one did: the system's service stopped, access was
    /// denied, the thread panicked. The [`Builder::notify`] function is called when it happens, and
    /// every handle is then closed ([`is_closed`](Self::is_closed) returns `true`). The returned
    /// error is a clone that keeps its source.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # let client = tutti_midi_os::Client::open()?;
    /// if let Some(error) = client.error() {
    ///     eprintln!("the MIDI service ended: {error}");
    /// }
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.owner.core.status.error()
    }

    /// The built-in backend this client uses: the one [`Builder::backend`] chose, or the first of
    /// [`Backend::available`]. `None` for a backend [`Builder::custom`] made.
    #[must_use]
    pub fn backend(&self) -> Option<Backend> {
        self.owner.backend
    }

    /// What this client's backend can do, as the backend reports it. Windows MIDI Services learns
    /// more about its system after it starts, so read this after [`Event::Ready`].
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        self.owner.interface.capabilities()
    }

    /// The backend [`Builder::custom`] made, as the type `T` it was made as, or `None` for a
    /// built-in backend or another type.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::custom::{ClientInterface, InputHandle, OpenInput, OpenOutput, OutputHandle};
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// /// A backend with no port to open.
    /// #[derive(Debug)]
    /// struct Quiet;
    ///
    /// impl ClientInterface for Quiet {
    ///     fn open_input(&self, _: OpenInput<'_>) -> Result<InputHandle, Error> {
    ///         Err(Error::Unsupported("no input"))
    ///     }
    ///
    ///     fn open_output(&self, _: OpenOutput<'_>) -> Result<OutputHandle, Error> {
    ///         Err(Error::Unsupported("no output"))
    ///     }
    /// }
    ///
    /// # fn main() -> Result<(), Error> {
    /// let client = Builder::new().custom(|_| Ok(Quiet)).open()?;
    /// assert!(client.as_custom::<Quiet>().is_some());
    /// assert!(client.backend().is_none());
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn as_custom<T: ClientInterface>(&self) -> Option<&T> {
        (&*self.owner.interface as &dyn Any).downcast_ref()
    }

    /// Closes the client and every handle opened from it, and joins the thread this crate started,
    /// if any.
    ///
    /// After `close`, [`Input::is_closed`], [`Output::is_closed`] and
    /// [`VirtualEndpoint::is_closed`] return `true` and sends fail with [`Error::Closed`]. Packets
    /// that [`Output::send_at`] scheduled and the system has not delivered are lost, so close each
    /// output first to have them delivered.
    ///
    /// The join waits for what the thread is doing, which can be a call of the system's driver, for
    /// at most [`Builder::close_timeout`](crate::Builder::close_timeout). On Windows MIDI Services a
    /// start of the service that is already in progress cannot be cancelled: at the bound its thread
    /// is left to end when the call returns, and [`error`](Self::error) is [`Error::TimedOut`].
    ///
    /// Closing a closed client does nothing. Called from the [`Builder::notify`] function it does
    /// not join the thread it is running on. Dropping the last of the client and its handles
    /// closes it too.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # let client = tutti_midi_os::Client::open()?;
    /// client.close();
    /// assert!(client.is_closed());
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    pub fn close(&self) {
        self.owner.end();
    }
}

#[cfg(test)]
mod tests;
