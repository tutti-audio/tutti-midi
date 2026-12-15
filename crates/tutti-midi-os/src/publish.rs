//! [`Published`]: a virtual UMP Endpoint this process publishes.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::function_block::Number;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::client::{Owner, Status};
use crate::input::InputState;
use crate::output::{OutputState, Sender};
use crate::{Arrival, Error, PortHandle, backend};

/// A virtual UMP Endpoint this process publishes: other applications see it as a port, read what
/// [`send`](Self::send) writes to it, and write to it what arrives at
/// [`next_event`](Self::next_event).
///
/// [`Client::publish`](crate::Client::publish) makes one. It has the methods of an
/// [`Input`](crate::Input) and an [`Output`](crate::Output) together: reading never waits,
/// sending never waits, and the same counts are kept. Dropping it, or [`close`](Self::close),
/// removes the Endpoint from the system.
///
/// # Thread safety
///
/// `Published` is `Send` and `Sync`, except on macOS, where it is `!Send`: a main-thread object.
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
pub struct Published {
    input: Arc<InputState>,
    sender: Sender,
    blocks: Vec<Number>,
    release: backend::Input,
}

impl Published {
    pub(crate) fn open(
        owner: &Arc<Owner>,
        main: MainThreadMarker,
        endpoint: &Endpoint,
    ) -> Result<Self, Error> {
        let core = &owner.core;
        let created = backend::publish(core, main, endpoint)?;
        let status = Arc::new(Status::default());
        let input = Arc::new(InputState::new(
            created.handle(),
            created.protocol(),
            core.settings.event_capacity,
            Arc::clone(&status),
        ));
        let output = Arc::new(OutputState::new(
            created.handle(),
            created.protocol(),
            status,
        ));
        let (sender, release) = created.start(core, &input);
        Ok(Self {
            input,
            sender: Sender::new(Arc::clone(owner), output, sender),
            blocks: endpoint.number_of_function_blocks().ids().collect(),
            release,
        })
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

    /// The Endpoint's port in the client's list.
    #[must_use]
    pub fn port(&self) -> PortHandle {
        self.input.port
    }

    /// The protocol the Endpoint is in.
    #[must_use]
    pub fn protocol(&self) -> Protocol {
        self.input.protocol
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

    /// Removes the Endpoint from the system and returns the result of the release.
    ///
    /// # Errors
    ///
    /// The system's error, as [`Error::Os`], where the release fails.
    pub fn close(self) -> Result<(), Error> {
        let sent = self.sender.close();
        let released = self.release.close();
        sent.and(released)
    }
}
