//! [`Sender`] and [`Receiver`]: the halves of a [`VirtualEndpoint`](crate::VirtualEndpoint) that carry its
//! packets across threads.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::core::Owner;
use crate::input_state::InputState;
use crate::{Arrival, Error, Output};

/// The sending half of a [`VirtualEndpoint`](crate::VirtualEndpoint): it does what
/// [`VirtualEndpoint::send`](crate::VirtualEndpoint::send) and
/// [`send_at`](crate::VirtualEndpoint::send_at) do, from any thread. Like
/// [`std::sync::mpsc::Sender`] it is made by the endpoint, cloned freely, and `Send` and `Sync`.
///
/// The Endpoint is removed when the [`VirtualEndpoint`](crate::VirtualEndpoint) is closed or
/// dropped, and a send after that is [`Error::Closed`].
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
    pub(crate) output: Arc<Output>,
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

    /// Why the Endpoint ended, if an error ended it.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.output.error()
    }
}

/// The receiving half of a [`VirtualEndpoint`](crate::VirtualEndpoint): it reads what
/// [`VirtualEndpoint::next_event`](crate::VirtualEndpoint::next_event) reads, from any thread. It is
/// `Send` and `Sync` and can be cloned; the clones read one queue.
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
    pub(crate) input: Arc<InputState>,
    pub(crate) owner: Arc<Owner>,
}

impl Receiver {
    /// Removes and returns the oldest [`Arrival`] written to the Endpoint by another application, or
    /// `None` if there is none. Like [`std::sync::mpsc::Receiver::try_recv`], it never waits.
    pub fn next_event(&self) -> Option<Arrival> {
        self.input.arrivals.pop()
    }

    /// The arrivals lost: the queue was full, the system's data was unreadable or invalid, or the
    /// Endpoint's protocol does not use the packet. The count is cumulative and is not reset by
    /// reading it. What arrives after the Endpoint is closed is not counted.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.input.losses()
    }

    /// Whether the Endpoint is closed: it was closed, delivery failed, or the client is closed.
    /// [`error`](Self::error) says why, if an error ended it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.input.status.is_closed() || self.owner.core.is_closed()
    }

    /// Why the Endpoint ended, if an error ended it.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.input
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }
}
