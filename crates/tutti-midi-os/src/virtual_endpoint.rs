//! [`VirtualEndpoint`]: a virtual UMP Endpoint this process publishes.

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
use crate::custom::{CommonTraits, InputInterface, InputSink, OutputSink, Publish};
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
/// `VirtualEndpoint` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where a browser's MIDI objects
/// cannot cross threads and it is neither.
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
    input: Arc<InputState>,
    output: Output,
    port: PortId,
    protocol: Option<Protocol>,
    blocks: Vec<Number>,
    release: ReceivingHalf,
}

/// The backend's half that receives, and the owner it lets go through when it drops.
#[derive(Debug)]
struct ReceivingHalf {
    backend: Arc<dyn InputInterface>,
    owner: Arc<Owner>,
}

impl Drop for ReceivingHalf {
    /// Has the backend let go of the Endpoint (`release`, which does nothing the second time); the
    /// half that sends is let go by its own drop.
    fn drop(&mut self) {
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
        owner.release_input(&published.input.0);
        owner.release_output(&published.output.0);
        if core.is_closed() {
            return Err(Error::Closed);
        }
        Ok(Self {
            input,
            output: Output::new(
                Arc::clone(owner),
                output,
                published.output.0,
                published.port,
                protocol,
            ),
            port: published.port,
            protocol,
            blocks: endpoint.number_of_function_blocks().ids().collect(),
            release: ReceivingHalf {
                backend: published.input.0,
                owner: Arc::clone(owner),
            },
        })
    }

    /// The backend's half of the Endpoint, as the type `T` a [`custom`](crate::custom) backend made
    /// it as: the half that receives, else the half that sends. `None` for a built-in backend or
    /// another type.
    #[must_use]
    pub fn as_custom<T: CommonTraits>(&self) -> Option<&T> {
        (*self.release.backend)
            .as_any()
            .downcast_ref()
            .or_else(|| self.output.backend_as_any().downcast_ref())
    }

    /// Removes and returns the oldest [`Arrival`] written to the Endpoint by another
    /// application, or `None` if there is none. It never waits.
    pub fn next_event(&self) -> Option<Arrival> {
        self.input.arrivals.pop()
    }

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
        self.input.arrivals.losses()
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

    /// Why the Endpoint ended, if it ended on an error. The
    /// [`Builder::notify`](crate::Builder::notify) hook is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.output.error()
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
        let sent = self.output.close();
        let released = self
            .release
            .owner
            .core
            .guarded_close(|| self.release.backend.close());
        sent.and(released)
    }
}

/// The protocol a virtual Endpoint is in, as its configuration says; `None` for a reserved value.
fn endpoint_protocol(endpoint: &Endpoint) -> Option<Protocol> {
    match endpoint.configuration().protocol {
        MaybeReserved::Value(protocol) => Some(protocol),
        MaybeReserved::Reserved(_) => None,
    }
}
