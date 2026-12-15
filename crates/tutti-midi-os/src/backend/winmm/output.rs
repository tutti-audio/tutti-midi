//! An output: the handle the application sends through, and the half the thread owns.
//!
//! Every send, now or later, is scheduled; the thread writes it to the driver when it is due, so a
//! call never waits on the driver, which may block in `midiOutShortMsg`.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_ump::midi1::U7;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::client::Platform;
use super::error::{self, os};
use super::outgoing::{Closing, Outgoing, Refusal};
use super::pacing::Pacing;
use super::sysex::sysex_bound;
use crate::core::Core;
use crate::midi1::{Wire, Writer};
use crate::output_state::OutputState;
use crate::{Error, Port};
use tutti_ump::Message;

/// How often the thread looks at a System Exclusive message the driver has not returned.
const LONG_POLL: Duration = Duration::from_millis(1);

/// What one turn of [`ThreadOutput::serve`] came to.
#[derive(Debug)]
pub(super) enum Turn {
    /// The output goes on: it waits at most this long for what is due next, or for nothing.
    Wait(Option<Duration>),
    /// The port is released and the output is gone. `failed` says it ended on an error, which the
    /// hook is called for.
    Done { failed: bool },
}

/// An output as the thread owns it: the port, the joiner of SysEx7 packets, and what is under way.
#[derive(Debug)]
pub(super) struct ThreadOutput {
    port: Option<tutti_winmm::Output>,
    outgoing: Arc<Outgoing>,
    state: Arc<OutputState>,
    writer: Writer,
    pacing: Pacing,
    /// The packets of the System Exclusive message being joined.
    joined: u64,
    /// Messages the joiner dropped for their length, counted lost so far.
    dropped_counted: u64,
    failure: Option<Error>,
}

impl ThreadOutput {
    /// Writes to the driver what is due at `now`, `moment` being the same time on the thread's own
    /// clock, and says how long the thread may wait.
    pub(super) fn serve(&mut self, now: Instant, moment: web_time::Instant) -> Turn {
        if self.outgoing.closing() == Closing::Now {
            return self.finish();
        }
        if let Some(deadline) = self.pacing.held_until() {
            let returned = match self.port.as_mut().map(tutti_winmm::Output::free_long) {
                Some(Ok(returned)) => returned,
                Some(Err(error)) => {
                    self.fail(os(error));
                    return self.finish();
                }
                None => true,
            };
            if returned {
                self.pacing.release();
            } else if moment >= deadline {
                self.fail(Error::timed_out(
                    "the driver to return a System Exclusive message",
                ));
                return self.finish();
            } else {
                return Turn::Wait(Some(
                    LONG_POLL.min(deadline.saturating_duration_since(moment)),
                ));
            }
        }
        if let Some(waiting) = self.send_due(now, moment) {
            return waiting;
        }
        let nothing_left = self.pacing.is_idle();
        if self.outgoing.closing() == Closing::AfterSending && nothing_left {
            return self.finish();
        }
        Turn::Wait(
            self.outgoing
                .next_due()
                .map(|due| due.saturating_duration_since(now)),
        )
    }

    /// Sends every packet that is due, and stops at a System Exclusive message the driver holds.
    /// Returns what to wait for if it stopped there.
    fn send_due(&mut self, now: Instant, moment: web_time::Instant) -> Option<Turn> {
        while let Some(ump) = self.pacing.next(now) {
            if let Some(bound) = self.send(ump) {
                self.pacing
                    .hold(moment.checked_add(bound).unwrap_or(moment));
                return Some(Turn::Wait(Some(LONG_POLL)));
            }
        }
        None
    }

    /// Writes one packet. A SysEx7 packet that completes a message hands the message to the driver
    /// and returns how long the driver may take to give it back. A write the driver refuses is
    /// counted lost, and the output goes on.
    fn send(&mut self, ump: Ump) -> Option<Duration> {
        let port = self.port.as_mut()?;
        let is_sysex = matches!(ump.decode(), Ok(Message::SysEx7(..)));
        let refused = |state: &OutputState, packets: u64| state.lose(Losses::lost(packets));
        let outcome = match self.writer.push(ump) {
            Wire::Voice(channel, message) => port.send_channel_voice(channel, &message),
            Wire::System(message) => port.send_system(&message),
            Wire::SysEx(payload) => {
                let packets = self.joined + 1;
                self.joined = 0;
                let bytes: Option<Vec<U7>> =
                    payload.bytes().iter().map(|byte| U7::new(*byte)).collect();
                let framed = payload.bytes().len() + 2;
                return match bytes.map(|bytes| port.send_sysex(&bytes)) {
                    Some(Ok(())) => Some(sysex_bound(framed)),
                    Some(Err(_)) | None => {
                        refused(&self.state, packets);
                        None
                    }
                };
            }
            Wire::Nothing => {
                if is_sysex {
                    self.joined += 1;
                }
                let dropped = self.writer.dropped().lost;
                if dropped > self.dropped_counted {
                    // A message past `sysex_capacity` was taken and is not sent.
                    self.state
                        .lose(Losses::lost(dropped - self.dropped_counted));
                    self.dropped_counted = dropped;
                    self.joined = 0;
                }
                Ok(())
            }
        };
        if outcome.is_err() {
            refused(&self.state, 1);
        }
        None
    }

    /// Ends the output on `error`, the first it has.
    fn fail(&mut self, error: Error) {
        self.state.status.fail(error.clone());
        self.failure.get_or_insert(error);
    }

    /// Discards what is waiting, counts it lost, and closes the port. The release is given to the
    /// handle that waits for it.
    fn finish(&mut self) -> Turn {
        let waiting = self.outgoing.discard();
        let current = self.pacing.abandon();
        // The packets of a System Exclusive message that was being joined are taken and not sent.
        let joined = usize::try_from(std::mem::take(&mut self.joined)).unwrap_or(usize::MAX);
        let lost = waiting + current + joined;
        if lost > 0 {
            self.state.lose(Losses::lost(lost as u64));
        }
        let closed = match self.port.take() {
            Some(port) => port.close().map_err(os),
            None => Ok(()),
        };
        let failed = self.failure.is_some();
        self.outgoing.release(match self.failure.take() {
            Some(error) => Err(error),
            None => closed,
        });
        Turn::Done { failed }
    }
}

impl Drop for ThreadOutput {
    /// An output that goes without being finished (the client closed, the thread panicked, or it
    /// was never taken by the thread) discards what it holds, counts it lost, closes the port and
    /// answers the handle that waits.
    fn drop(&mut self) {
        if self.port.is_some() {
            self.outgoing.request(Closing::Now);
            let _ = self.finish();
        }
    }
}

/// The handle's half of an output: schedules for the thread, and asks it to end.
#[derive(Debug)]
pub(crate) struct Output {
    outgoing: Arc<Outgoing>,
    platform: Platform,
    core: Arc<Core>,
    state: Arc<OutputState>,
}

impl Output {
    /// Schedules `packets` for now: the whole messages the schedule has room for. A message the
    /// schedule has no room for, and what follows it, is not taken.
    pub(crate) fn send(&self, _state: &OutputState, packets: &[Ump]) -> Result<(), Error> {
        let now = self.core.clock.now();
        match self.outgoing.push_prefix(now, packets) {
            Ok(taken) => {
                self.platform.wake_or_fail(&self.core);
                if taken < packets.len() {
                    return Err(Error::WouldBlock { taken });
                }
                Ok(())
            }
            Err(_) => Err(Error::Closed),
        }
    }

    /// Schedules `packets` for `at`, all of them or none.
    pub(crate) fn send_at(
        &self,
        _core: &Core,
        _state: &OutputState,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<()>> {
        match self.outgoing.push(at, packets) {
            Ok(()) => {
                self.platform.wake_or_fail(&self.core);
                Ok(())
            }
            Err(Refusal::Full) => Err(TrySendError::Full(())),
            Err(Refusal::Ended) => Err(TrySendError::Disconnected(())),
        }
    }

    /// The packets this crate holds for their time.
    pub(crate) fn scheduled(&self) -> usize {
        self.outgoing.len()
    }

    /// Waits for the thread to send what is scheduled, at most the client's close timeout, and to
    /// release the port.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled at the bound: they are discarded, and
    /// counted in `unsent` and in the error. The error that ended the output, or the port's own refusal to close.
    pub(crate) fn close(self) -> Result<(), Error> {
        let lost_before = self.state.unsent().lost;
        self.outgoing.request(Closing::AfterSending);
        self.platform.wake_or_fail(&self.core);
        match self
            .outgoing
            .wait_released(self.core.settings.close_timeout)
        {
            Some(result) => result,
            None => {
                // The thread discards what is left and counts it; the count is read once it has.
                self.outgoing.request(Closing::Now);
                self.platform.wake_or_fail(&self.core);
                let _ = self
                    .outgoing
                    .wait_released(self.core.settings.close_timeout);
                let lost = self.state.unsent().lost.saturating_sub(lost_before);
                Err(Error::timed_out_unsent(
                    "the scheduled packets to be sent",
                    Losses::lost(lost),
                ))
            }
        }
    }
}

impl Drop for Output {
    /// Has the thread discard what is scheduled and release the port, without waiting for it. The
    /// thread counts what it discarded, which is not readable after a drop; `close` reports it.
    fn drop(&mut self) {
        self.outgoing.request(Closing::Now);
        self.platform.wake_or_fail(&self.core);
    }
}

/// Opens `port`, and hands it to the thread.
///
/// The handle is noted as open on the port before it connects, so a port that goes away while it
/// does ends it with [`Error::NotFound`].
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone or has moved, [`Error::ResourceBusy`] if another
/// application holds it, and [`Error::Os`] for the call of winmm that failed.
pub(crate) fn open_output(
    core: &Arc<Core>,
    platform: &Platform,
    listed: &Port,
    state: &Arc<OutputState>,
) -> Result<Output, Error> {
    let handle = listed.handle;
    let port = platform
        .output_port(handle)
        .ok_or(Error::NotFound(handle))?;
    core.opened_on(handle, &state.status)?;
    let opened = match tutti_winmm::Output::open(&port) {
        // The list moved between the look and the open: look again, once, and open what the port
        // is now.
        Err(tutti_winmm::Error::PortMoved { .. }) => {
            platform.look(core);
            let port = platform
                .output_port(handle)
                .ok_or(Error::NotFound(handle))?;
            tutti_winmm::Output::open(&port)
        }
        opened => opened,
    }
    .map_err(|error| error::open(error, handle))?;
    let outgoing = Arc::new(Outgoing::new(core.settings.scheduled_capacity));
    let writer = Writer::new(core.settings.sysex_capacity).map_err(|_| {
        Error::invalid(
            "sysex_capacity",
            "a capacity the joiner of SysEx7 packets can hold",
        )
    })?;
    let output = ThreadOutput {
        port: Some(opened),
        pacing: Pacing::new(Arc::clone(&outgoing)),
        outgoing: Arc::clone(&outgoing),
        state: Arc::clone(state),
        writer,
        joined: 0,
        dropped_counted: 0,
        failure: None,
    };
    // A thread that has ended gives the output back, which is let go here: nothing would send for it.
    if platform.give_output(output).is_err() {
        return Err(Error::Closed);
    }
    platform.wake_or_fail(core);
    Ok(Output {
        outgoing,
        platform: platform.clone(),
        core: Arc::clone(core),
        state: Arc::clone(state),
    })
}
