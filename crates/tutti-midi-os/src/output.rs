//! [`Output`]: a port opened for writing.

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::core::Owner;
use crate::custom::OutputInterface;
use crate::output_state::OutputState;
use crate::packet_filter::PacketFilter;
use crate::{Error, PortId};

/// A port opened for writing: the packets sent here go to the port.
///
/// [`Client::open_output`](crate::Client::open_output) opens one. [`send`](Self::send) sends
/// now and [`send_at`](Self::send_at) at a time of the client's clock. Neither waits for the
/// destination: a destination that is full is reported, not waited for.
///
/// The Protocol a port is in decides what it takes (M2-104 sections 3.2 and 3.3.1): a MIDI 1.0
/// port takes every message type but 0x4 (MIDI 2.0 Channel Voice), and a MIDI 2.0 port every
/// type but 0x2 (MIDI 1.0 Channel Voice). This crate never translates between them, so
/// [`send`](Self::send) refuses a packet the port does not take with [`Error::NotInProtocol`]
/// and [`send_at`](Self::send_at) counts it in [`unsent`](Self::unsent). A port whose Protocol is
/// not agreed (`None`) refuses nothing. On a backend whose wire is a MIDI 1.0 byte stream (WinMM,
/// Web MIDI; section 6.2) a packet that has no bytes there is refused too, with
/// [`Error::NoByteStreamForm`].
///
/// # Closing and dropping
///
/// [`close`](Self::close) waits for the packets scheduled with [`send_at`](Self::send_at) to be
/// delivered, for at most [`Builder::close_timeout`](crate::Builder::close_timeout), and ends with
/// [`Error::TimedOut`] if some are still waiting at the bound. Dropping does not wait: the packets
/// still scheduled are discarded. The count is not readable after a drop; call `close` to learn
/// what was lost ([`Error::TimedOut`] carries it).
///
/// # Calling from an audio callback
///
/// [`send`](Self::send) and [`send_at`](Self::send_at) do not wait for the destination, but they
/// may take a short lock and allocate: they copy the packets for the thread that sends them
/// (WinMM), take the lock of the system's queue (ALSA), or call the system's API (Windows MIDI
/// Services). Do not call them from an audio callback; hand the packets to another thread.
///
/// # Thread safety
///
/// `Output` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where a browser's MIDI objects
/// cannot cross threads and it is neither.
///
/// # Examples
///
/// ```no_run
/// use std::time::Duration;
/// use tutti_midi_os::tutti_ump::Ump;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let client = tutti_midi_os::Client::open()?;
/// # while !matches!(client.next_event(), Some(tutti_midi_os::Event::Ready)) {
/// #     std::thread::yield_now();
/// # }
/// let port = client.ports().into_iter().find(|port| port.direction.is_output()).unwrap();
/// let output = client.open_output(&port)?;
/// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
/// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
/// output.send(&[note_on])?;
/// // The note ends half a second from now, by the client's clock.
/// output.send_at(client.now() + Duration::from_millis(500), &[note_off])?;
/// // Closing waits for the note off to be delivered; dropping the output instead would lose it.
/// output.close()?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Output {
    owner: Arc<Owner>,
    state: Arc<OutputState>,
    backend: Arc<dyn OutputInterface>,
    port: PortId,
    protocol: Option<Protocol>,
    filter: PacketFilter,
}

impl Output {
    pub(crate) fn new(
        owner: Arc<Owner>,
        state: Arc<OutputState>,
        backend: Arc<dyn OutputInterface>,
        port: PortId,
        protocol: Option<Protocol>,
    ) -> Self {
        let filter = PacketFilter::new(protocol, owner.interface.capabilities().is_byte_stream());
        Self {
            owner,
            state,
            backend,
            port,
            protocol,
            filter,
        }
    }

    pub(crate) fn backend_as_any(&self) -> &dyn Any {
        &*self.backend
    }

    /// The backend's own object for this output, as the type `T`, or `None` for a built-in backend
    /// or another type. A backend given to [`Builder::custom`](crate::Builder::custom) returns it
    /// from [`open_output`](crate::custom::ClientInterface::open_output); see the example in the
    /// [`custom`](crate::custom) module.
    #[must_use]
    pub fn as_custom<T: OutputInterface>(&self) -> Option<&T> {
        self.backend_as_any().downcast_ref()
    }

    /// Sends `packets` now, in order. It does not wait for the destination.
    ///
    /// A destination that is full takes a prefix of whole messages: the call returns
    /// [`Error::WouldBlock`] with `taken` packets taken, and may be repeated for
    /// `&packets[taken..]`. A message of several packets (a System Exclusive message) that the
    /// destination fills inside is cut: it is taken whole, its head sent, and its tail counted
    /// in [`unsent`](Self::unsent), because the head cannot be sent twice. When that message is the
    /// last of the call, every packet is taken and the call returns `Ok(())`.
    ///
    /// # Errors
    ///
    /// - [`Error::NotInProtocol`] or [`Error::NoByteStreamForm`] with the position of the first
    ///   packet the port does not take. Nothing is sent.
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
        if self.is_closed() {
            return Err(Error::Closed);
        }
        if let Some((index, refusal)) = self.filter.first_refused(packets) {
            return Err(refusal.error(index));
        }
        if packets.is_empty() {
            return Ok(());
        }
        let sent = match self.backend.send(packets) {
            // A prefix is taken, never the whole call and never more than it holds.
            Err(Error::WouldBlock { taken }) if taken >= packets.len() => {
                Err(Error::backend_mistake(format!(
                    "`WouldBlock` with {taken} of {} packets taken",
                    packets.len()
                )))
            }
            Err(error) => Err(error.into_backend_error()),
            Ok(()) => Ok(()),
        };
        if matches!(sent, Err(Error::Closed)) {
            // The system closed the port: the output is closed, and `error` returns `Closed` unless it
            // already has another error.
            self.state.status.fail(Error::Closed);
        }
        sent
    }

    /// Sends `packets` at `at`, an instant of the client's clock ([`Client::now`](crate::Client::now));
    /// an `at` already past sends them now. ALSA's queue, Core MIDI, Windows MIDI Services and the
    /// browser hold the packets until their time; WinMM sends at once, so this crate's thread holds
    /// them. Where this crate counts the packets that wait, at most
    /// [`scheduled_capacity`](crate::Builder::scheduled_capacity) wait at once.
    /// Like [`send`](Self::send), it does not wait for the destination.
    ///
    /// A packet the port does not take is not scheduled and is counted in
    /// [`unsent`](Self::unsent); the call is otherwise accepted. A packet that cannot be sent
    /// when its time comes is counted there too.
    ///
    /// # Errors
    ///
    /// - [`TrySendError::Full`] with every packet of the call if it cannot be taken whole: the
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
        if self.is_closed() {
            return Err(TrySendError::Disconnected(packets.to_vec()));
        }
        // A packet the port does not take is counted refused at the call, and the call is
        // otherwise accepted.
        let refused = packets
            .iter()
            .filter(|ump| self.filter.refuses(**ump))
            .count();
        let kept: Cow<'_, [Ump]> = if refused == 0 {
            Cow::Borrowed(packets)
        } else {
            Cow::Owned(
                packets
                    .iter()
                    .copied()
                    .filter(|ump| !self.filter.refuses(*ump))
                    .collect(),
            )
        };
        if !kept.is_empty() {
            self.backend
                .send_at(at, &kept)
                .map_err(|error| match error {
                    TrySendError::Full(()) => TrySendError::Full(packets.to_vec()),
                    TrySendError::Disconnected(()) => {
                        // The output ended: it is closed from now on, and `error` returns `Closed`
                        // unless it already has another error.
                        self.state.status.fail(Error::Closed);
                        TrySendError::Disconnected(packets.to_vec())
                    }
                })?;
        }
        if refused > 0 {
            self.state.lose(Losses::refused(refused as u64));
        }
        Ok(())
    }

    /// The port this output writes.
    #[must_use]
    pub fn port(&self) -> PortId {
        self.port
    }

    /// The protocol the port was in when the output was opened, as
    /// [`Port::protocol`](crate::Port::protocol) reports it: `None` if none was agreed.
    #[must_use]
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// How many packets this crate holds for [`send_at`](Self::send_at): 0 where the system
    /// holds them.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.backend.scheduled()
    }

    /// The packets taken and then not sent: refused when their time came, cut inside a message,
    /// refused because the port's protocol does not use them, or discarded at close. The count is
    /// cumulative and is not reset by reading it.
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.state.unsent()
    }

    /// Whether the output is closed: it was closed, the port is gone, a send failed for good, or
    /// the client is closed. [`error`](Self::error) says why, if an error ended it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.owner.core.is_closed()
    }

    /// Why the output ended, if an error ended it. The
    /// [`Builder::notify`](crate::Builder::notify) function is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.state
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }

    /// Waits for the packets scheduled with [`send_at`](Self::send_at) to be delivered, for at most
    /// [`Builder::close_timeout`](crate::Builder::close_timeout), then releases the port.
    ///
    /// On WinMM the call can take up to twice that bound. The thread that owns the port releases it:
    /// `close` waits once for the scheduled packets to be sent, and when that wait ends at the bound
    /// it has the thread discard them and waits once more for the release, because the thread may
    /// still be inside a `midiOutShortMsg` or `midiOutLongMsg` that the driver has not returned from.
    ///
    /// Do not call it from the [`Builder::notify`](crate::Builder::notify) function: the wait
    /// would block the thread that calls the function.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled at the bound. They are lost with the
    /// output, as at a drop, and the count is in the error (`unsent`), because `close` consumes the
    /// output and [`unsent`](Self::unsent) cannot be read after it. So close earlier, or give a longer
    /// [`Builder::close_timeout`](crate::Builder::close_timeout), to have them delivered.
    /// [`Error::Os`] where the system cannot say how many packets it holds, or refuses to close the
    /// port.
    ///
    /// The queue reports no packets once the last has left it, which can be an instant before the
    /// receiver has it: `close` ends when the system has delivered, not when the application at
    /// the other end has read.
    pub fn close(self) -> Result<(), Error> {
        self.close_shared()
    }

    /// [`close`](Self::close) for an output that other handles share: the output is closed, and
    /// the backend is asked to close, once whoever calls first.
    pub(crate) fn close_shared(&self) -> Result<(), Error> {
        self.state.status.close();
        self.owner.core.guarded_close(|| self.backend.close())
    }

    /// Closes the output and has the backend let go of its object now, for an output that other
    /// handles share: a send of theirs is then refused as closed. It does not wait.
    pub(crate) fn release_shared(&self) {
        self.state.status.close();
        self.owner.core.guarded(|| self.backend.release());
    }
}

impl Drop for Output {
    /// Closes the output's state, so later calls are refused, then has the backend let go of the
    /// port (`release`, which discards what it holds without waiting and does nothing the second
    /// time).
    fn drop(&mut self) {
        self.state.status.close();
        self.owner.core.guarded(|| self.backend.release());
    }
}
