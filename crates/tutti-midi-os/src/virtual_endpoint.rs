//! [`VirtualEndpoint`]: a virtual UMP Endpoint this process publishes, and the [`Sender`] and
//! [`Receiver`] that carry its packets across threads.

use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::function_block::Number;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::core::Owner;
use crate::custom::{InputSink, OutputSink, Publish, VirtualEndpointInterface};
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::status::Status;
use crate::{Arrival, Error, Output, PortId};

/// A virtual UMP Endpoint this process publishes: other applications see it as a port, read what
/// [`send`](Self::send) writes to it, and write to it what arrives at
/// [`next_event`](Self::next_event).
///
/// [`Client::publish`](crate::Client::publish) makes one. It has the methods of an
/// [`Input`](crate::Input) and an [`Output`] together: reading never waits,
/// sending never waits, and the same counts are kept. Dropping it, or [`close`](Self::close),
/// removes the Endpoint from the system.
///
/// # Thread safety
///
/// `VirtualEndpoint` is neither `Send` nor `Sync` on any target: it is a main-thread object (Apple
/// documents Core MIDI's `MIDIUMPMutableEndpoint` as one). [`Client::publish`](crate::Client::publish),
/// [`close`](Self::close) and the drop run on the thread that holds the
/// [`MainThreadMarker`], and the endpoint never leaves it. Its packets do: [`sender`](Self::sender) gives
/// a [`Sender`] and [`receiver`](Self::receiver) a [`Receiver`], which are `Send` and `Sync` and can be
/// cloned, so the audio thread or any other sends and reads while the endpoint stays where it is. The
/// names are those of [`std::sync::mpsc`]: a sending half and a receiving half of one endpoint.
///
/// ```compile_fail,E0277
/// fn is_send<T: Send>() {}
/// is_send::<tutti_midi_os::VirtualEndpoint>();
/// ```
///
/// ```compile_fail,E0277
/// fn is_sync<T: Sync>() {}
/// is_sync::<tutti_midi_os::VirtualEndpoint>();
/// ```
///
/// ```
/// fn is_send_and_sync<T: Send + Sync>() {}
/// is_send_and_sync::<tutti_midi_os::virtual_endpoint::Sender>();
/// is_send_and_sync::<tutti_midi_os::virtual_endpoint::Receiver>();
/// ```
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
/// use tutti_midi_os::tutti_ump::Ump;
/// use tutti_midi_os::tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
/// use tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let main = MainThreadMarker::new().expect("called on the main thread");
/// let endpoint = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi1)
///     .name(EndpointName::new("My Synth")?)
///     .build()?;
/// let client = tutti_midi_os::Client::open()?;
/// let published = client.publish(main, &endpoint)?;
/// // Echo what other applications write back to them.
/// while let Some(arrival) = published.next_event() {
///     published.send(&[arrival.ump])?;
/// }
/// published.close()?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct VirtualEndpoint {
    receiver: Receiver,
    sender: Sender,
    port: PortId,
    protocol: Option<Protocol>,
    blocks: Vec<Number>,
    release: ReleaseOnDrop,
    /// Makes the type neither `Send` nor `Sync` whatever the backend's object is.
    _main: PhantomData<*const ()>,
}

/// The backend's Endpoint object, and the owner it lets go through when it drops.
#[derive(Debug)]
struct ReleaseOnDrop {
    backend: Box<dyn VirtualEndpointInterface>,
    /// The half that sends, which other threads may still hold.
    output: Arc<Output>,
    owner: Arc<Owner>,
}

impl Drop for ReleaseOnDrop {
    /// Has the backend let go of the Endpoint and of the half that sends (`release`, which does
    /// nothing the second time), as [`close`](VirtualEndpoint::close) does, without waiting: a
    /// [`Sender`] that outlives the Endpoint is refused as closed.
    fn drop(&mut self) {
        self.output.release_shared();
        self.owner.core.guarded(|| self.backend.release());
    }
}

impl VirtualEndpoint {
    pub(crate) fn open(
        owner: &Arc<Owner>,
        main: MainThreadMarker,
        endpoint: &Endpoint,
    ) -> Result<Self, Error> {
        let core = &owner.core;
        let protocol = endpoint_protocol(endpoint);
        let status = Arc::new(Status::default());
        let input = Arc::new(InputState::new(
            core.settings.event_capacity,
            Arc::clone(&status),
            protocol == Some(Protocol::Midi1),
        ));
        let output = Arc::new(OutputState::new(status));
        let published = owner
            .interface
            .publish(Publish::new(
                main,
                endpoint,
                protocol,
                InputSink::new(Arc::clone(core), Arc::clone(&input)),
                OutputSink::new(Arc::clone(core), Arc::clone(&output)),
            ))
            .map_err(Error::into_backend_error)?;
        owner.release_output(&published.output.0);
        if core.is_closed() {
            return Err(Error::Closed);
        }
        let sender_output = Arc::new(Output::new(
            Arc::clone(owner),
            output,
            published.output.0,
            published.port,
            protocol,
        ));
        Ok(Self {
            receiver: Receiver {
                input,
                owner: Arc::clone(owner),
            },
            sender: Sender {
                output: Arc::clone(&sender_output),
            },
            port: published.port,
            protocol,
            blocks: endpoint.number_of_function_blocks().ids().collect(),
            release: ReleaseOnDrop {
                backend: published.endpoint,
                output: Arc::clone(&sender_output),
                owner: Arc::clone(owner),
            },
            _main: PhantomData,
        })
    }

    /// The backend's object of the Endpoint, as the type `T` a [`custom`](crate::custom) backend
    /// made it as: the Endpoint object, else the half that sends. `None` for a built-in backend or
    /// another type.
    #[must_use]
    pub fn as_custom<T: std::any::Any>(&self) -> Option<&T> {
        (*self.release.backend)
            .as_any()
            .downcast_ref()
            .or_else(|| self.sender.output.backend_as_any().downcast_ref())
    }

    /// A [`Sender`] of the Endpoint, which can cross threads.
    #[must_use]
    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    /// A [`Receiver`] of the Endpoint, which can cross threads. Every receiver of an Endpoint reads
    /// the same queue: an arrival goes to the one that reads first.
    #[must_use]
    pub fn receiver(&self) -> Receiver {
        self.receiver.clone()
    }

    /// Removes and returns the oldest [`Arrival`] written to the Endpoint by another
    /// application, or `None` if there is none. It never waits.
    pub fn next_event(&self) -> Option<Arrival> {
        self.receiver.next_event()
    }

    /// Sends `packets` to the applications that read the Endpoint, now. See
    /// [`Output::send`](crate::Output::send).
    ///
    /// # Errors
    ///
    /// As [`Output::send`](crate::Output::send).
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.sender.send(packets)
    }

    /// Sends `packets` at `at`, an instant of the client's clock. See
    /// [`Output::send_at`](crate::Output::send_at).
    ///
    /// # Errors
    ///
    /// As [`Output::send_at`](crate::Output::send_at).
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.sender.send_at(at, packets)
    }

    /// The Function Block numbers other applications read, in block order. Core MIDI numbers the
    /// blocks itself.
    #[must_use]
    pub fn blocks(&self) -> &[Number] {
        &self.blocks
    }

    /// The Endpoint's own port, as the id other applications subscribe to. The client's own
    /// ports are never listed, so this id is not in [`Client::ports`](crate::Client::ports)
    /// and cannot be given to [`Client::open_input`](crate::Client::open_input).
    #[must_use]
    pub fn port(&self) -> PortId {
        self.port
    }

    /// The protocol the Endpoint is in.
    #[must_use]
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// The arrivals lost: the queue was full, or the system's data was unreadable or invalid.
    /// Cumulative, never reset on read.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.receiver.losses()
    }

    /// How many packets this crate holds for [`send_at`](Self::send_at): 0 where the system holds
    /// them.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.sender.scheduled()
    }

    /// The packets taken and then not sent. See [`Output::unsent`](crate::Output::unsent).
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.sender.unsent()
    }

    /// Whether the Endpoint is closed: it was closed, delivery failed, or the client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    /// Why the Endpoint ended, if it ended on an error. The
    /// [`Builder::notify`](crate::Builder::notify) hook is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.sender.error()
    }

    /// Waits for the packets scheduled with [`send_at`](Self::send_at) to be delivered, as
    /// [`Output::close`](crate::Output::close) does, then removes the Endpoint from the system and
    /// waits, for at most [`Builder::close_timeout`](crate::Builder::close_timeout), until it is
    /// gone.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled, or the Endpoint is still there, at the
    /// bound. The two waits each have the bound, so `close` can take twice it.
    pub fn close(self) -> Result<(), Error> {
        let sent = self.sender.output.close_shared();
        // Senders may outlive the Endpoint: the backend lets go of what they hold.
        self.sender.output.release_shared();
        let released = self
            .release
            .owner
            .core
            .guarded_close(|| self.release.backend.close());
        sent.and(released)
    }
}

/// The sending half of a [`VirtualEndpoint`]: what [`VirtualEndpoint::send`] and
/// [`send_at`](VirtualEndpoint::send_at) do, from any thread. It is the type of the same name in
/// [`std::sync::mpsc`] by its shape: made by the endpoint, cloned freely, and `Send` and `Sync`.
///
/// It keeps the Endpoint's output open: the Endpoint is removed when the [`VirtualEndpoint`] is
/// closed or dropped, and a send after that is [`Error::Closed`].
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
/// use tutti_midi_os::tutti_ump::Ump;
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
/// let sender = published.sender();
/// std::thread::spawn(move || sender.send(&[Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])]))
///     .join()
///     .expect("the thread ran")?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Sender {
    output: Arc<Output>,
}

impl Sender {
    /// Sends `packets` to the applications that read the Endpoint, now. See
    /// [`Output::send`](crate::Output::send).
    ///
    /// # Errors
    ///
    /// As [`Output::send`](crate::Output::send).
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.output.send(packets)
    }

    /// Sends `packets` at `at`, an instant of the client's clock. See
    /// [`Output::send_at`](crate::Output::send_at).
    ///
    /// # Errors
    ///
    /// As [`Output::send_at`](crate::Output::send_at).
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.output.send_at(at, packets)
    }

    /// How many packets this crate holds for [`send_at`](Self::send_at): 0 where the system holds
    /// them.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.output.scheduled()
    }

    /// The packets taken and then not sent. See [`Output::unsent`](crate::Output::unsent).
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.output.unsent()
    }

    /// Whether the Endpoint is closed: it was closed, delivery failed, or the client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.output.is_closed()
    }

    /// Why the Endpoint ended, if it ended on an error.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.output.error()
    }
}

/// The receiving half of a [`VirtualEndpoint`]: what [`VirtualEndpoint::next_event`] reads, from any
/// thread. It is `Send` and `Sync` and can be cloned; the clones read one queue.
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
/// let receiver = published.receiver();
/// std::thread::spawn(move || while let Some(arrival) = receiver.next_event() {
///     println!("{:?}", arrival.ump);
/// });
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Receiver {
    input: Arc<InputState>,
    owner: Arc<Owner>,
}

impl Receiver {
    /// Removes and returns the oldest [`Arrival`] written to the Endpoint by another application, or
    /// `None` if there is none. It never waits.
    pub fn next_event(&self) -> Option<Arrival> {
        self.input.arrivals.pop()
    }

    /// The arrivals lost: the queue was full, or the system's data was unreadable or invalid.
    /// Cumulative, never reset on read.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.input.arrivals.losses()
    }

    /// Whether the Endpoint is closed: it was closed, delivery failed, or the client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.input.status.is_closed() || self.owner.core.is_closed()
    }

    /// Why the Endpoint ended, if it ended on an error.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.input
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }
}

/// The protocol a virtual Endpoint is in, as its configuration says; `None` for a reserved value.
fn endpoint_protocol(endpoint: &Endpoint) -> Option<Protocol> {
    match endpoint.configuration().protocol {
        MaybeReserved::Value(protocol) => Some(protocol),
        MaybeReserved::Reserved(_) => None,
    }
}
