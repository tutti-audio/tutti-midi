//! [`Output`]: a port opened for writing.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_rt_lock::Mutex;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::client::{Owner, Status};
use crate::midi1::{first_without_midi1_form, has_midi1_form};
use crate::{Error, PortHandle, backend};

/// What an output and the thread that serves it share: the packets taken and not sent, and
/// whether it is closed.
#[derive(Debug)]
pub(crate) struct OutputState {
    pub(crate) port: PortHandle,
    pub(crate) protocol: Protocol,
    unsent: Mutex<Losses>,
    pub(crate) status: Arc<Status>,
}

impl OutputState {
    /// The state of an output to `port`, in `protocol`; `status` is shared with the input half
    /// of a [`Published`](crate::Published).
    pub(crate) fn new(port: PortHandle, protocol: Protocol, status: Arc<Status>) -> Self {
        Self {
            port,
            protocol,
            unsent: Mutex::new(Losses::ZERO),
            status,
        }
    }

    /// Counts packets taken and then not sent.
    pub(crate) fn lose(&self, losses: Losses) {
        *self.unsent.lock() += losses;
    }
}

/// The sending half of an [`Output`] and of a [`Published`](crate::Published).
#[derive(Debug)]
pub(crate) struct Sender {
    owner: Arc<Owner>,
    state: Arc<OutputState>,
    backend: backend::Output,
}

impl Sender {
    pub(crate) fn new(
        owner: Arc<Owner>,
        state: Arc<OutputState>,
        backend: backend::Output,
    ) -> Self {
        Self {
            owner,
            state,
            backend,
        }
    }

    pub(crate) fn port(&self) -> PortHandle {
        self.state.port
    }

    pub(crate) fn protocol(&self) -> Protocol {
        self.state.protocol
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.owner.core.is_closed()
    }

    pub(crate) fn error(&self) -> Option<Error> {
        self.state
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }

    pub(crate) fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        if self.state.protocol == Protocol::Midi1
            && let Some(index) = first_without_midi1_form(packets)
        {
            return Err(Error::NoMidi1Form { index });
        }
        if packets.is_empty() {
            return Ok(());
        }
        self.backend.send(&self.state, packets)
    }

    pub(crate) fn send_at(
        &self,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<Vec<Ump>>> {
        if self.is_closed() {
            return Err(TrySendError::Disconnected(packets.to_vec()));
        }
        // A packet with no MIDI 1.0 form on a MIDI 1.0 port is counted refused at the call, and
        // the call is otherwise accepted.
        let (kept, refused): (Cow<'_, [Ump]>, usize) = if self.state.protocol == Protocol::Midi1 {
            let kept: Vec<Ump> = packets
                .iter()
                .copied()
                .filter(|ump| has_midi1_form(*ump))
                .collect();
            let refused = packets.len() - kept.len();
            if refused == 0 {
                (Cow::Borrowed(packets), 0)
            } else {
                (Cow::Owned(kept), refused)
            }
        } else {
            (Cow::Borrowed(packets), 0)
        };
        if !kept.is_empty() {
            self.backend
                .send_at(&self.owner.core, &self.state, at, &kept)
                .map_err(|error| match error {
                    TrySendError::Full(()) => TrySendError::Full(packets.to_vec()),
                    TrySendError::Disconnected(()) => TrySendError::Disconnected(packets.to_vec()),
                })?;
        }
        if refused > 0 {
            self.state.lose(Losses::refused(refused as u64));
        }
        Ok(())
    }

    pub(crate) fn scheduled(&self) -> usize {
        self.backend.scheduled()
    }

    pub(crate) fn unsent(&self) -> Losses {
        *self.state.unsent.lock()
    }

    pub(crate) fn close(self) -> Result<(), Error> {
        self.state.status.close();
        self.backend.close()
    }
}

/// A port opened for output: the packets sent here go to the port.
///
/// [`Client::open_output`](crate::Client::open_output) opens one. [`send`](Self::send) sends
/// now and [`send_at`](Self::send_at) at a time of the client's clock; neither ever waits.
///
/// A packet with no MIDI 1.0 form (M2-104 Appendix D.2: MIDI 2.0 Channel Voice, Data, Flex Data
/// and UMP Stream messages, and Utility messages but NOOP) cannot go to a MIDI 1.0 port: this
/// crate never translates MIDI 2.0 to MIDI 1.0, so [`send`](Self::send) refuses it by name and
/// [`send_at`](Self::send_at) counts it in [`unsent`](Self::unsent).
///
/// # Closing and dropping
///
/// [`close`](Self::close) releases the port and returns the result of the release; the packets
/// this crate still holds for [`send_at`](Self::send_at) are discarded and counted in
/// [`unsent`](Self::unsent). Dropping does the same without a result, and never waits.
///
/// # Thread safety
///
/// `Output` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// use std::time::Duration;
/// use tutti_midi_os::tutti_ump::Ump;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = tutti_midi_os::Client::open()?;
/// # std::thread::sleep(Duration::from_millis(200));
/// let port = client.ports().into_iter().find(|port| port.direction.is_output()).unwrap();
/// let output = client.open_output(&port)?;
/// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
/// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
/// output.send(&[note_on])?;
/// // The note ends half a second from now, by the client's clock.
/// output.send_at(client.now() + Duration::from_millis(500), &[note_off])?;
/// output.close()?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Output {
    sender: Sender,
}

impl Output {
    pub(crate) fn new(
        owner: Arc<Owner>,
        state: Arc<OutputState>,
        backend: backend::Output,
    ) -> Self {
        Self {
            sender: Sender::new(owner, state, backend),
        }
    }

    /// Sends `packets` now, in order. It never waits.
    ///
    /// A destination that is full takes a prefix of whole messages: the call returns
    /// [`Error::WouldBlock`] with `taken` packets taken, and may be repeated for
    /// `&packets[taken..]`. A message of several packets (a System Exclusive message) that the
    /// destination fills inside is cut: it is taken whole, its head sent, and its tail counted
    /// in [`unsent`](Self::unsent), because the head cannot be sent twice.
    ///
    /// # Errors
    ///
    /// - [`Error::NoMidi1Form`] with the position of the first packet that has no MIDI 1.0 form,
    ///   on a MIDI 1.0 port. Nothing is sent.
    /// - [`Error::WouldBlock`] as above.
    /// - [`Error::Closed`] if the output or the client is closed, and [`Error::Os`] for a call of
    ///   the system that failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::Error;
    /// use tutti_midi_os::tutti_ump::Ump;
    ///
    /// # fn demo(output: &tutti_midi_os::Output) -> Result<(), Error> {
    /// let packets = [Ump::masked([0x2090_3C64, 0, 0, 0]), Ump::masked([0x2090_3E64, 0, 0, 0])];
    /// match output.send(&packets) {
    ///     Ok(()) => {}
    ///     // The destination took a prefix: send `&packets[taken..]` when it has room again.
    ///     Err(Error::WouldBlock { taken }) => println!("{taken} packets taken"),
    ///     Err(error) => return Err(error),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.sender.send(packets)
    }

    /// Sends `packets` at `at`, an instant of the client's clock ([`Client::now`](crate::Client::now));
    /// an `at` already past sends them now. Where the system holds them by time (ALSA's queue,
    /// Core MIDI, Windows MIDI Services) it does; where it takes no time on a send (WinMM) this
    /// crate's thread holds them, at most
    /// [`scheduled_capacity`](crate::Builder::scheduled_capacity) at once.
    ///
    /// A packet with no MIDI 1.0 form on a MIDI 1.0 port is not scheduled and is counted in
    /// [`unsent`](Self::unsent); the call is otherwise accepted. A packet that cannot be sent
    /// when its time comes is counted there too.
    ///
    /// # Errors
    ///
    /// - [`TrySendError::Full`] with every packet of the call if it cannot be held whole: the
    ///   scheduled capacity is reached, the system's pool has no room for all of it, the call is
    ///   larger than the system takes at once, or `at` is beyond the system's window. None is
    ///   scheduled.
    /// - [`TrySendError::Disconnected`] with every packet if the output or the client is closed
    ///   or the port is gone ([`error`](Self::error) says why).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::mpsc::TrySendError;
    /// use std::time::Duration;
    /// use tutti_midi_os::tutti_ump::Ump;
    ///
    /// # fn demo(client: &tutti_midi_os::Client, output: &tutti_midi_os::Output) {
    /// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
    /// match output.send_at(client.now() + Duration::from_millis(250), &[note_off]) {
    ///     Ok(()) => {}
    ///     // Refused whole: nothing is scheduled, and the packets come back.
    ///     Err(TrySendError::Full(packets)) => println!("{} packets refused", packets.len()),
    ///     Err(TrySendError::Disconnected(_)) => println!("closed: {:?}", output.error()),
    /// }
    /// # }
    /// ```
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.sender.send_at(at, packets)
    }

    /// The port this output writes.
    #[must_use]
    pub fn port(&self) -> PortHandle {
        self.sender.port()
    }

    /// The protocol the destination takes.
    #[must_use]
    pub fn protocol(&self) -> Protocol {
        self.sender.protocol()
    }

    /// How many packets this crate holds for [`send_at`](Self::send_at): 0 where the system
    /// holds them.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.sender.scheduled()
    }

    /// The packets taken and then not sent: refused when their time came, cut inside a message,
    /// or discarded at close. Cumulative, never reset on read.
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.sender.unsent()
    }

    /// Whether the output is closed: it was closed, the port is gone, a send failed for good, or
    /// the client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    /// Why the output ended, if it ended on an error. The
    /// [`Builder::notify`](crate::Builder::notify) hook is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.sender.error()
    }

    /// Releases the port and returns the result of the release.
    ///
    /// # Errors
    ///
    /// The system's error, as [`Error::Os`], where the release fails.
    pub fn close(self) -> Result<(), Error> {
        self.sender.close()
    }
}
