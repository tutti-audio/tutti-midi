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

/// A port opened to send to it, such as a synthesizer.
///
/// [`Client::open_output`](crate::Client::open_output) opens one. [`send`](Self::send) sends now
/// and [`send_at`](Self::send_at) at a time you choose. Neither waits for the destination: a full
/// one is reported instead.
///
/// # Examples
///
/// Play middle C for half a second:
///
/// ```no_run
/// use std::time::Duration;
/// use tutti_midi_os::tutti_ump::Ump;
///
/// # fn play(client: &tutti_midi_os::Client, output: tutti_midi_os::Output)
/// # -> Result<(), Box<dyn std::error::Error>> {
/// // MIDI 1.0 Note On and Note Off for key 60 (0x3C) on the first channel.
/// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
/// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
/// output.send(&[note_on])?;
/// output.send_at(client.now() + Duration::from_millis(500), &[note_off])?;
/// // `close` waits for the Note Off. Dropping the output now would lose it.
/// output.close()?;
/// # Ok(())
/// # }
/// ```
///
/// # What a port takes
///
/// A port's protocol decides which packets it takes (M2-104 sections 3.2 and 3.3.1):
///
/// | Port speaks | Refuses |
/// |---|---|
/// | MIDI 1.0 | message type 0x4 (MIDI 2.0 Channel Voice) |
/// | MIDI 2.0 | message type 0x2 (MIDI 1.0 Channel Voice) |
/// | not yet agreed (`None`) | nothing |
///
/// This crate never translates between the two. [`send`](Self::send) refuses such a packet with
/// [`Error::NotInProtocol`], and [`send_at`](Self::send_at) counts it in [`unsent`](Self::unsent).
///
/// A port that speaks MIDI 1.0 as bytes (WinMM, Web MIDI) also refuses a packet with no byte form,
/// with [`Error::NoByteStreamForm`] (section 6.2).
///
/// # Closing and dropping
///
/// [`close`](Self::close) keeps the scheduled packets from being lost. Dropping does not wait, so
/// packets still scheduled may be lost without your being told. Call `close` to learn what was
/// lost.
///
/// # Calling from an audio callback
///
/// Do not send from an audio callback; hand the packets to another thread. A send does not wait for
/// the destination, but it may take a short lock and allocate.
///
/// # Platform-specific behavior
///
/// On WinMM a send copies the packets for the crate's sending thread. On Linux it takes the lock
/// of the sequencer client, and on Windows MIDI Services it calls into the system.
///
/// `Output` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where it is neither.
///
/// Dropping an output discards the packets still scheduled, except in a web browser, which still
/// delivers them. On macOS the discard cancels everything scheduled to that destination, other
/// applications' packets included.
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

    /// Returns the object your own backend made for this output, if it is a `T`.
    ///
    /// Returns `None` for a built-in backend or another type. See the example in the
    /// [`custom`](crate::custom) module.
    #[must_use]
    pub fn as_custom<T: OutputInterface>(&self) -> Option<&T> {
        self.backend_as_any().downcast_ref()
    }

    /// Sends `packets` now, in order, without waiting for the destination.
    ///
    /// A full destination takes whole messages from the front and returns [`Error::WouldBlock`]
    /// with the number of packets `taken`. You may send `&packets[taken..]` again later.
    ///
    /// A message of several packets (System Exclusive) that the destination fills part-way through
    /// is counted as taken: its start is sent and the rest is counted in [`unsent`](Self::unsent),
    /// because the start cannot be sent twice. If it is the last message, the call returns
    /// `Ok(())`.
    ///
    /// # Platform-specific behavior
    ///
    /// This calls `snd_seq_ump_event_output_direct` on Linux, `MIDISendEventList` on macOS and
    /// `MIDIOutput.send` in a browser. On WinMM the crate's thread later calls `midiOutShortMsg`,
    /// or `midiOutLongMsg` for System Exclusive. On Windows MIDI Services it sends through the
    /// endpoint connection.
    ///
    /// WinMM and web browsers send whole System Exclusive messages, joined up to
    /// [`sysex_capacity`](crate::Builder::sysex_capacity); a longer one is counted in
    /// [`unsent`](Self::unsent). A browser also refuses System Exclusive without
    /// [`Builder::sysex`](crate::Builder::sysex), and it is counted there. macOS refuses a single
    /// message larger than one event list (65,536 bytes) with [`Error::TooLong`].
    ///
    /// # Errors
    ///
    /// - [`Error::NotInProtocol`] or [`Error::NoByteStreamForm`], with the position of the first
    ///   packet the port does not take. Nothing is sent.
    /// - [`Error::WouldBlock`] if the destination is full.
    /// - [`Error::Closed`] if the output or the client is closed.
    /// - [`Error::Os`] if a call of the system failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::Error;
    /// use tutti_midi_os::tutti_ump::Ump;
    ///
    /// # fn demo(output: &tutti_midi_os::Output) -> Result<(), Error> {
    /// // Two Note Ons: keys 60 and 62.
    /// let packets = [Ump::masked([0x2090_3C64, 0, 0, 0]), Ump::masked([0x2090_3E64, 0, 0, 0])];
    /// match output.send(&packets) {
    ///     Ok(()) => {}
    ///     // Send `&packets[taken..]` when there is room again.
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

    /// Schedules `packets` to be sent at `at`, a time of the client's clock.
    ///
    /// A time that has passed means now. What several calls schedule for one time is sent in the
    /// order of the calls.
    ///
    /// A packet the port does not take is left out and counted in [`unsent`](Self::unsent), and the
    /// rest is accepted. So is a packet that cannot be sent when its time comes.
    ///
    /// # Platform-specific behavior
    ///
    /// Linux, macOS, Windows MIDI Services and web browsers keep the packets until their time.
    /// WinMM can only send at once, so the crate's thread keeps them.
    ///
    /// On macOS and both Windows backends at most
    /// [`scheduled_capacity`](crate::Builder::scheduled_capacity) packets wait at once.
    ///
    /// [`TrySendError::Full`] also means: on Linux, that the kernel's event pool is full; on macOS,
    /// that the call is larger than one event list (65,536 bytes); on Windows MIDI Services, that
    /// `at` is further ahead than the service accepts.
    ///
    /// # Errors
    ///
    /// Either error gives back every packet of the call, and none is scheduled:
    ///
    /// - [`TrySendError::Full`] if the call cannot be taken whole. The scheduled capacity or the
    ///   system's buffer is full, the call is too large, or `at` is too far ahead for the system.
    /// - [`TrySendError::Disconnected`] if the output or client is closed or the port is gone;
    ///   [`error`](Self::error) says why.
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
    /// let in_a_quarter_second = client.now() + Duration::from_millis(250);
    /// match output.send_at(in_a_quarter_second, &[note_off]) {
    ///     Ok(()) => {}
    ///     // Nothing is scheduled, and the packets come back.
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

    /// Returns the id of the port this output sends to.
    #[must_use]
    pub fn port(&self) -> PortId {
        self.port
    }

    /// Returns the protocol the port spoke when the output was opened.
    ///
    /// `None` if none was agreed; see [`Port::protocol`](crate::Port::protocol).
    #[must_use]
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// Returns whether the port takes `packet`, see [what a port takes](Self#what-a-port-takes).
    ///
    /// [`send`](Self::send) refuses a call with one that it does not take, and
    /// [`send_at`](Self::send_at) leaves it out. So what keeps track of what was sent, to end
    /// notes, asks this first.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::tutti_ump::Ump;
    ///
    /// # fn demo(output: tutti_midi_os::Output, packet: Ump) {
    /// if !output.takes(packet) {
    ///     println!("this port does not take it");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn takes(&self, packet: Ump) -> bool {
        !self.filter.refuses(packet)
    }

    /// Returns how many packets the crate itself is keeping for [`send_at`](Self::send_at).
    ///
    /// It is 0 where the system keeps them instead.
    ///
    /// # Platform-specific behavior
    ///
    /// Only WinMM counts here. Linux, macOS, Windows MIDI Services and web browsers keep scheduled
    /// packets themselves, so it is 0.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.backend.scheduled()
    }

    /// Returns how many packets were accepted and then not sent.
    ///
    /// They were refused when their time came, cut off inside a message, not usable in the port's
    /// protocol, or discarded at close. The count only grows.
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.state.unsent()
    }

    /// Returns `true` if nothing more can be sent.
    ///
    /// That is so if the output or the client was closed, the port is gone, or a send failed for
    /// good. [`error`](Self::error) says why, if an error ended it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state.status.is_closed() || self.owner.core.is_closed()
    }

    /// Returns the error that ended the output, if one did.
    ///
    /// The [`Builder::notify`](crate::Builder::notify) function is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.state
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }

    /// Releases the port, without losing the packets still scheduled.
    ///
    /// The wait is at most [`Builder::close_timeout`](crate::Builder::close_timeout).
    ///
    /// The call may wait until they are sent, which can be an instant before the other application
    /// has read them. Do not call `close` from the [`Builder::notify`](crate::Builder::notify)
    /// function: the wait would block the thread that calls that function.
    ///
    /// # Platform-specific behavior
    ///
    /// On WinMM the call can take twice the limit: once for the scheduled packets, then, after
    /// discarding them, once for the release, because the driver may not have returned from a send.
    ///
    /// Linux waits until the kernel's queue has delivered. macOS and Windows MIDI Services report
    /// no delivery, so the call waits until the time of the last packet. A web browser returns at
    /// once: the port is left open and the page delivers what is due.
    ///
    /// On macOS, packets still scheduled at the limit are cancelled together with everything else
    /// scheduled to that destination, other applications' packets included.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still waiting at the limit. They are lost, and the
    /// error's `unsent` says how many, since the output is gone. Close earlier, or allow a longer
    /// timeout, to have them sent. [`Error::Os`] if the system cannot say how many it has left, or
    /// refuses to close the port.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::Error;
    ///
    /// # fn demo(output: tutti_midi_os::Output) {
    /// match output.close() {
    ///     Ok(()) => println!("everything was sent"),
    ///     Err(Error::TimedOut { unsent, .. }) => println!("not sent: {unsent:?}"),
    ///     Err(error) => println!("{error}"),
    /// }
    /// # }
    /// ```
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
