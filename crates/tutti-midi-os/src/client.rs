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

/// A connection to the computer's MIDI system.
///
/// Everything starts here. A `Client` lists the MIDI ports, tells you when one appears or
/// disappears, and opens a port as an [`Input`] or an [`Output`]. Make one with [`Client::open`],
/// or with a [`Builder`] to change a setting.
///
/// # Platform-specific behavior
///
/// On Linux the thread polls ALSA's sequencer. On macOS it runs Core MIDI's run loop, and it is
/// never joined: it lasts as long as the process, because Apple says not to dispose of the
/// process's client. So a process can have one open `Client` on macOS.
///
/// On Windows, WinMM's thread lists the ports and sends on time. It may be inside
/// `midiOutShortMsg`, which may not return until the device has the message. Windows MIDI Services
/// starts two threads while its service starts and none after, because the system's own threads
/// deliver.
///
/// A web browser needs no thread. There `Client` is neither `Send` nor `Sync`, because a browser's
/// MIDI objects cannot cross threads; elsewhere it is both.
///
/// # Examples
///
/// Ports are listed after opening returns, and [`Event::Ready`] says the list is complete. This
/// waits for it and prints the ports:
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
///
/// while !std::iter::from_fn(|| client.next_event()).any(|event| event == Event::Ready) {
///     if let Some(error) = client.error() {
///         return Err(error.into());
///     }
///     woken.recv()?;
/// }
///
/// for port in client.ports() {
///     println!("{} ({})", port.name, port.direction);
/// }
/// # Ok(())
/// # }
/// ```
///
/// Then keep reading events to follow devices as they are plugged and unplugged:
///
/// ```no_run
/// use tutti_midi_os::{Client, Event};
///
/// # fn follow(client: &Client) {
/// while let Some(event) = client.next_event() {
///     match event {
///         Event::Present(port) => println!("plugged: {}", port.name),
///         Event::Gone(id) => println!("unplugged: port {id}"),
///         _ => {}
///     }
/// }
/// # }
/// ```
///
/// # What blocks
///
/// [`next_event`](Self::next_event), [`ports`](Self::ports) and the sends never wait. Of the
/// methods here only [`close`](Self::close) and [`publish`](Self::publish) can block, each for a
/// time the [`Builder`] limits.
///
/// Inputs, outputs and virtual Endpoints share the client's state, so they keep working after the
/// `Client` value is dropped.
///
/// # Threads
///
/// Where the system needs something waiting, the client starts a thread and names it
/// `tutti-midi-os`. [`close`](Self::close), or dropping the last of the client and its handles,
/// stops and joins it.
///
/// That last drop waits for what the thread is doing, which may be a call into a system driver.
/// The wait is at most [`Builder::close_timeout`](crate::Builder::close_timeout), and a call still
/// in progress then is left on its thread. Do not drop a client on a thread that must not block,
/// such as an audio callback.
///
/// # Time
///
/// [`now`](Self::now) counts microseconds since the client was opened.
/// [`Arrival::arrived_at`](crate::Arrival::arrived_at) and the `at` of [`Output::send_at`] are
/// instants of the same clock. Instants of two clients cannot be compared, nor can those of a
/// client and a `tutti-network-midi-udp` link.
#[derive(Debug)]
pub struct Client {
    owner: Arc<Owner>,
}

impl Client {
    /// Opens a client with the default settings.
    ///
    /// This is `Builder::new().open()`. It returns at once, so the list of ports is still empty.
    ///
    /// # Platform-specific behavior
    ///
    /// This calls `snd_seq_open` on Linux, `MIDIClientCreate` on macOS, `MidiSession.Create` on
    /// Windows MIDI Services and `navigator.requestMIDIAccess` in a browser. WinMM has no call that
    /// opens a client: the ports are listed.
    ///
    /// A browser may ask the user for permission, and no port is listed until they answer.
    ///
    /// On macOS and in a browser `open` returns before the client has started. A process can have
    /// one client on macOS, and a second is refused with [`Error::ResourceBusy`].
    ///
    /// # Errors
    ///
    /// As [`Builder::open`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::{Client, Error};
    ///
    /// match Client::open() {
    ///     Ok(client) => println!("opened on {:?}", client.backend()),
    ///     // A target with no MIDI, or a Linux build with an old alsa-lib.
    ///     Err(Error::Unsupported(why)) => println!("no MIDI here: {why}"),
    ///     Err(error) => return Err(error),
    /// }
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

    /// Returns the ports the system offers, as of the events you have read.
    ///
    /// It does not ask the system: it reads the client's own list, which is empty until
    /// [`Event::Ready`].
    ///
    /// # Platform-specific behavior
    ///
    /// On WinMM the list is read again every
    /// [`list_interval`](crate::Builder::list_interval), so a change shows that much later. A web
    /// browser lists only the ports that are connected. On Linux the list usually includes the
    /// system's "Midi Through" port.
    ///
    /// # Examples
    ///
    /// The ports you can send to:
    ///
    /// ```no_run
    /// # fn print_outputs(client: &tutti_midi_os::Client) {
    /// for port in client.ports().iter().filter(|port| port.direction.is_output()) {
    ///     println!("{}: {}", port.id, port.name);
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn ports(&self) -> Vec<Port> {
        self.owner.core.ports()
    }

    /// Removes and returns the oldest [`Event`], or `None` if there is none.
    ///
    /// Like [`std::sync::mpsc::Receiver::try_recv`], it never waits; [`Builder::notify`] says when
    /// to call it again. If events arrive faster than they are read, the excess is discarded and
    /// counted in [`losses`](Self::losses).
    ///
    /// # Platform-specific behavior
    ///
    /// WinMM reports no changes, so they are found when the list is read again. On macOS a port is
    /// reported as present again when the system learns something new about its MIDI 2.0 device.
    ///
    /// # Examples
    ///
    /// Read every event that is waiting:
    ///
    /// ```no_run
    /// # fn drain(client: &tutti_midi_os::Client) {
    /// while let Some(event) = client.next_event() {
    ///     println!("{event:?}");
    /// }
    /// // `None` means nothing is waiting now, not that nothing will come.
    /// # }
    /// ```
    pub fn next_event(&self) -> Option<Event> {
        self.owner.core.next_event()
    }

    /// Opens `port` to receive what it sends.
    ///
    /// `port` is a `&Port`, a [`PortId`] or the id's number. The input is opened in the protocol
    /// the port is in ([`Port::protocol`]), so the system converts nothing. If your application
    /// negotiates another protocol, open the port again.
    ///
    /// # Platform-specific behavior
    ///
    /// This calls `snd_seq_connect_from` on Linux, `MIDIInputPortCreateWithProtocol` and
    /// `MIDIPortConnectSource` on macOS, `midiInOpen` and `midiInStart` on WinMM, and
    /// `MidiSession.CreateEndpointConnection` on Windows MIDI Services. In a browser it listens on
    /// the `MIDIInput`.
    ///
    /// Most WinMM drivers refuse a port another application has open, with [`Error::ResourceBusy`].
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed.
    /// - [`Error::NotReady`] before [`Event::Ready`].
    /// - [`Error::NotFound`] if the id is not listed. A stale id never opens another device.
    /// - [`Error::WrongDirection`] if the port does not allow input.
    /// - [`Error::ResourceBusy`] if another application has the port to itself.
    /// - [`Error::Os`] if a call of the system failed.
    ///
    /// # Examples
    ///
    /// Open the first port that has an input:
    ///
    /// ```no_run
    /// # fn listen(client: &tutti_midi_os::Client) -> Result<(), Box<dyn std::error::Error>> {
    /// let port = client
    ///     .ports()
    ///     .into_iter()
    ///     .find(|port| port.direction.is_input())
    ///     .ok_or("no MIDI input")?;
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

    /// Opens `port` to send to it.
    ///
    /// `port` is a `&Port`, a [`PortId`] or the id's number. The output is opened for the protocol
    /// the port is in ([`Port::protocol`]).
    ///
    /// # Platform-specific behavior
    ///
    /// This calls `snd_seq_connect_to` on Linux, `MIDIOutputPortCreate` on macOS, `midiOutOpen` on
    /// WinMM and `MidiSession.CreateEndpointConnection` on Windows MIDI Services. In a browser it
    /// uses the `MIDIOutput`.
    ///
    /// # Errors
    ///
    /// As [`open_input`](Self::open_input), with [`Error::WrongDirection`] if the port does not
    /// allow output.
    ///
    /// # Examples
    ///
    /// Press middle C on the first port that has an output:
    ///
    /// ```no_run
    /// use tutti_midi_os::tutti_ump::Ump;
    ///
    /// # fn play(client: &tutti_midi_os::Client) -> Result<(), Box<dyn std::error::Error>> {
    /// let port = client
    ///     .ports()
    ///     .into_iter()
    ///     .find(|port| port.direction.is_output())
    ///     .ok_or("no MIDI output")?;
    /// let output = client.open_output(&port)?;
    /// // A MIDI 1.0 Note On: key 60 (0x3C), velocity 100 (0x64) (M2-104 section 7.3).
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

    /// Creates a virtual device that other applications see as a MIDI port.
    ///
    /// They read what [`VirtualEndpoint::send`] writes, and what they write arrives at
    /// [`VirtualEndpoint::next_event`]. MIDI 2.0 calls such a device a *UMP Endpoint*, and
    /// `endpoint` describes it: its name and protocol.
    ///
    /// The device is removed when the [`VirtualEndpoint`] is closed or dropped. The value stays on
    /// this thread; its [`sender`](VirtualEndpoint::sender) and
    /// [`receiver`](VirtualEndpoint::receiver) can cross threads.
    ///
    /// `main` proves that the call is on the main thread; get it with [`MainThreadMarker::new`].
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux this calls `snd_seq_create_ump_endpoint`. On macOS it creates a
    /// `MIDIUMPMutableEndpoint`, which must be done on the main thread; the call blocks until the
    /// client has started and while the system refuses a step, each for at most
    /// [`Builder::publish_timeout`](crate::Builder::publish_timeout). You need not wait for
    /// [`Event::Ready`] first. Linux takes `main` only so that the signature is the same. Windows
    /// and web browsers have no virtual device and return [`Error::Unsupported`].
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux the kernel translates what a MIDI 2.0 Endpoint sends to a program that takes
    /// MIDI 1.0 UMP, and from 6.5 up to at least 7.4 does it wrong: a very soft Note On (velocity
    /// below `0x0200`) arrives as a Note Off, Registered and Assignable Controllers are dropped,
    /// and a Program Change with a bank carries a stray byte (fixed in the kernel's main branch,
    /// in no release up to 7.4). If such programs matter, publish in MIDI 1.0, and end a note
    /// with a Note Off: the same kernels hand a Note On of velocity 0 on to a MIDI 2.0 program as
    /// a Note On.
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed.
    /// - [`Error::NoDeviceIdentity`] if `endpoint` declares no Device Identity.
    /// - [`Error::Unsupported`] where the system has no virtual Endpoint (Windows, the web).
    /// - [`Error::TimedOut`] on Core MIDI if the client has not started, or a step is still
    ///   refused, at the publish timeout. If its start failed, the error that it failed with.
    /// - [`Error::Os`] if a call of the system failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
    /// use tutti_midi_os::tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
    /// use tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
    /// use tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let main = MainThreadMarker::new().expect("called on the main thread");
    /// // Who makes it. This one is free software: a product that is sold needs its maker's own
    /// // System Exclusive id (M2-101 Appendix D).
    /// let identity = IdentityReply::MIDI2_NON_COMMERCIAL;
    /// // Other applications see "My Synth", which speaks MIDI 2.0.
    /// let endpoint = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
    ///     .identity(identity)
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

    /// Returns the current time of the client's clock.
    ///
    /// Use it to say when [`Output::send_at`] should send.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::time::Duration;
    ///
    /// # fn demo(client: &tutti_midi_os::Client) {
    /// // 10 milliseconds from now, for `Output::send_at`.
    /// let at = client.now() + Duration::from_millis(10);
    /// println!("{} microseconds since the client opened", at.as_micros());
    /// # }
    /// ```
    #[must_use]
    pub fn now(&self) -> Instant {
        self.owner.core.clock.now()
    }

    /// Returns the client's clock, which [`now`](Self::now) reads and arrivals are stamped by.
    ///
    /// Use it to convert between the client's times and your own `web_time::Instant`
    /// ([`std::time::Instant`] except in a browser). The copy stays valid after the client is
    /// gone.
    ///
    /// # Examples
    ///
    /// When a packet arrived, and when to send in a quarter of a second of your own time:
    ///
    /// ```no_run
    /// use std::time::{Duration, Instant};
    ///
    /// # fn demo(client: &tutti_midi_os::Client, arrival: tutti_midi_os::Arrival) {
    /// let clock = client.clock();
    /// let arrived: Instant = clock.to_reading(arrival.arrived_at);
    /// let send_at = clock.to_instant(Instant::now() + Duration::from_millis(250));
    /// # }
    /// ```
    #[must_use]
    pub fn clock(&self) -> Clock {
        self.owner.core.clock
    }

    /// Returns how many events were lost because the queue was full before they were read.
    ///
    /// The count only grows: reading it does not reset it.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.owner.core.event_losses()
    }

    /// Returns the client's name, from [`Builder::name`](crate::Builder::name) or its default.
    ///
    /// A virtual Endpoint without a name of its own has this one.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.owner.core.settings.name
    }

    /// Returns `true` if [`close`](Self::close) was called or an error ended the client.
    ///
    /// [`error`](Self::error) tells the two apart.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.owner.core.is_closed()
    }

    /// Returns the error that ended the client, or `None` if no error did.
    ///
    /// Such errors are about the whole system: the service stopped, access was denied, the thread
    /// panicked. When one happens the [`Builder::notify`] function is called and every handle is
    /// closed. The returned error is a clone that keeps its source.
    ///
    /// # Platform-specific behavior
    ///
    /// In a web browser a refusal by the user or the page's policy arrives here as
    /// [`Error::PermissionDenied`]. On macOS and Windows MIDI Services the client starts after
    /// `open` returns, so a failed start arrives here too.
    ///
    /// # Examples
    ///
    /// A closed client has no error if you closed it yourself:
    ///
    /// ```no_run
    /// # let client = tutti_midi_os::Client::open()?;
    /// if let Some(error) = client.error() {
    ///     eprintln!("the MIDI service ended: {error}");
    /// }
    /// client.close();
    /// assert!(client.is_closed());
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.owner.core.status.error()
    }

    /// Returns the built-in backend in use, or `None` for one made by [`Builder::custom`].
    ///
    /// It is the one [`Builder::backend`] chose, or the first of [`Backend::available`].
    #[must_use]
    pub fn backend(&self) -> Option<Backend> {
        self.owner.backend
    }

    /// Returns what this client's backend can do.
    ///
    /// # Platform-specific behavior
    ///
    /// Windows MIDI Services learns more about its system after it starts, so read this after
    /// [`Event::Ready`] there. [`Capabilities`] lists what each system reports.
    ///
    /// # Examples
    ///
    /// Ask before offering to create a virtual device:
    ///
    /// ```no_run
    /// # fn demo(client: &tutti_midi_os::Client) {
    /// if client.capabilities().has_virtual_endpoint() {
    ///     println!("`publish` works here");
    /// }
    /// # }
    /// ```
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

    /// Closes the client and everything opened from it.
    ///
    /// Afterwards [`Input::is_closed`], [`Output::is_closed`] and [`VirtualEndpoint::is_closed`]
    /// return `true` and sends fail with [`Error::Closed`]. Dropping the last of the client and its
    /// handles closes it too.
    ///
    /// Packets scheduled with [`Output::send_at`] that the system has not delivered are lost. Close
    /// each output first to have them delivered.
    ///
    /// The call joins the crate's thread, if there is one. It waits at most
    /// [`Builder::close_timeout`](crate::Builder::close_timeout) for what that thread is doing,
    /// which may be a call into a driver.
    ///
    /// Closing a closed client does nothing. Called from the [`Builder::notify`] function, it does
    /// not join the thread it is running on.
    ///
    /// # Platform-specific behavior
    ///
    /// A start of Windows MIDI Services cannot be cancelled: at the limit its thread is left to
    /// finish, and [`error`](Self::error) is [`Error::TimedOut`]. On macOS the process's Core MIDI
    /// client is kept, and its run-loop thread is not joined.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # let client = tutti_midi_os::Client::open()?;
    /// client.close();
    /// assert!(client.is_closed());
    /// // Closing again does nothing.
    /// client.close();
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    pub fn close(&self) {
        self.owner.end();
    }
}

#[cfg(test)]
mod tests;
