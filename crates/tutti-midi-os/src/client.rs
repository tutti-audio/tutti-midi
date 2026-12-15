//! [`Client`]: the process's connection to the operating system's MIDI service.

use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::Instant;
use tutti_ump::discovery::Endpoint;
use tutti_ump::tutti_units::Losses;

use crate::builder::Settings;
use crate::core::{Core, Owner};
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::status::Status;
use crate::time::Clock;
use crate::{
    Backend, Builder, Error, Event, Input, Output, Port, PortDirection, PortHandle,
    VirtualEndpoint, backend,
};

/// The process's connection to the operating system's MIDI service: it lists the ports the
/// system offers, reports ports that appear or vanish, opens ports for input and output, and
/// publishes a virtual Endpoint where the system can.
///
/// [`Client::open`] makes one with the defaults of a [`Builder`]; use the builder to choose a
/// setting. Opening returns at once. Where the system needs a thread to wait (ALSA's poll,
/// Core MIDI's run loop, WinMM's list and timed sends), the client starts one, named
/// `tutti-midi-os`, and owns it: [`close`](Self::close), and dropping the last of the client and
/// its [`Input`], [`Output`] and [`VirtualEndpoint`] handles, stop it and join it. Nothing about the
/// thread is in the API. Windows MIDI Services and Web MIDI need none: the system's threads
/// deliver. Read what happens with [`next_event`](Self::next_event), which never
/// waits; [`Builder::notify`] sets a hook that says an event may be waiting.
///
/// Every handle keeps the client's shared state, so it outlives the `Client` value.
///
/// Dropping the last of them joins the client's thread, and the join waits for the thread to be out
/// of what it is doing, which can be a call of the system's driver (WinMM's `midiOutShortMsg` may
/// not return until the device has the message), or, on Windows MIDI Services, the start of the
/// service, which Windows ends. The drop of a client is not for an audio thread either.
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
///             Event::Gone(handle) => println!("gone: {}", u64::from(handle)),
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
    /// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
    /// #     std::thread::yield_now();
    /// # }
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
    /// [`VirtualEndpoint::send`] writes, and what they write arrives at [`VirtualEndpoint::next_event`].
    /// `main` proves the call is on the main thread, which macOS 15 needs and every other
    /// target takes for the same shape.
    ///
    /// The Endpoint is removed from the system when the [`VirtualEndpoint`] is closed or dropped.
    ///
    /// # Errors
    ///
    /// - [`Error::Closed`] if the client is closed.
    /// - [`Error::Unsupported`] where the system has no virtual Endpoint: Windows and the web.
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

    /// The events lost because the queue was full before they were read: cumulative, never
    /// reset on read.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.owner.core.event_losses()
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

    /// The backend this client uses: the one [`Builder::backend`] chose, or the first of
    /// [`Backend::available`].
    #[must_use]
    pub fn backend(&self) -> Backend {
        self.owner.core.platform.backend()
    }

    /// Closes the client: its handles then report [`is_closed`](Input::is_closed) and refuse sends
    /// with [`Error::Closed`], and it stops what delivers to the client and joins its thread, if it
    /// has one. It waits for nothing the system owes, except a start of the system's service that
    /// is still inside the system's call, which Windows ends. Packets an [`Output`] scheduled and
    /// the system has not delivered are lost, so close the outputs first to have them delivered.
    /// Closing a client that is closed does nothing, and called from the [`Builder::notify`] hook
    /// it does not join the thread it runs on.
    ///
    /// Dropping the last of the client and its handles does the same.
    pub fn close(&self) {
        self.owner.end();
    }
}

#[cfg(test)]
mod tests;
