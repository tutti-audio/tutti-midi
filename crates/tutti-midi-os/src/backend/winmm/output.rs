//! An output: the handle the application sends through, and the half the thread owns.
//!
//! Every send, now or later, is scheduled; the thread writes it to the driver when it is due, so a
//! call never waits on the driver, which may block in `midiOutShortMsg`.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_ump::midi1::U7;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::client::Shared;
use super::error::{self, os};
use super::outgoing::{Closing, Outgoing, Refusal};
use super::sending::Sending;
use super::sysex::sysex_bound;
use crate::custom::{Context, OutputInterface, OutputSink};
use crate::midi1::{Wire, Writer};
use crate::{Error, Port};
use tutti_ump::Message;

/// How often the thread looks at a System Exclusive message the driver has not returned.
const LONG_POLL: Duration = Duration::from_millis(1);

/// What a poll of an output tells the thread: `Continue` with how long it may wait for what is due
/// next (`None`: for nothing), or `Break` when the port is released and the output is gone.
pub(super) type Poll = ControlFlow<(), Option<Duration>>;

/// An output as the thread owns it: the port, the joiner of SysEx7 packets, and what is under way.
#[derive(Debug)]
pub(super) struct ThreadOutput {
    port: Option<tutti_winmm::Output>,
    outgoing: Arc<Outgoing>,
    sink: OutputSink,
    writer: Writer,
    /// The data bytes of the System Exclusive message the joiner completed, as the binding takes
    /// them: sized for `sysex_capacity` at the open, so a send does not grow it.
    sysex: Vec<U7>,
    sending: Sending,
    /// The packets of the System Exclusive message being joined.
    joined: u64,
    /// What the joiner has dropped, counted lost so far.
    dropped_counted: Losses,
    failure: Option<Error>,
}

impl ThreadOutput {
    /// Writes to the driver what is due at `now`, `moment` being the same time on the thread's own
    /// clock, and says how long the thread may wait.
    pub(super) fn poll(&mut self, now: Instant, moment: web_time::Instant) -> Poll {
        if self.outgoing.closing() == Some(Closing::Now) {
            return self.finish();
        }
        if let Some(deadline) = self.sending.return_deadline() {
            let returned = match self.port.as_mut().map(tutti_winmm::Output::free_long) {
                Some(Ok(returned)) => returned,
                Some(Err(error)) => {
                    self.fail(os(error));
                    return self.finish();
                }
                None => true,
            };
            if returned {
                self.sending.returned();
            } else if moment >= deadline {
                self.fail(Error::timed_out(
                    "the driver to return a System Exclusive message",
                ));
                return self.finish();
            } else {
                return ControlFlow::Continue(Some(
                    LONG_POLL.min(deadline.saturating_duration_since(moment)),
                ));
            }
        }
        if let Some(waiting) = self.send_due(now, moment) {
            return waiting;
        }
        let nothing_left = self.sending.is_idle();
        if self.outgoing.closing() == Some(Closing::AfterSending) && nothing_left {
            return self.finish();
        }
        ControlFlow::Continue(
            self.outgoing
                .next_due()
                .map(|due| due.saturating_duration_since(now)),
        )
    }

    /// Sends every packet that is due, and stops at a System Exclusive message the driver holds.
    /// Returns what to wait for if it stopped there.
    fn send_due(&mut self, now: Instant, moment: web_time::Instant) -> Option<Poll> {
        while let Some(ump) = self.sending.next(now) {
            if let Some(bound) = self.send(ump) {
                self.sending
                    .await_return(moment.checked_add(bound).unwrap_or(moment));
                return Some(ControlFlow::Continue(Some(LONG_POLL)));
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
        let written = match self.writer.push(ump) {
            Wire::Voice(channel, message) => port.send_channel_voice(channel, &message),
            Wire::System(message) => port.send_system(&message),
            Wire::SysEx(payload) => {
                let packets = self.joined + 1;
                self.joined = 0;
                let framed = payload.bytes().len() + 2;
                // The payload is 7-bit by its type, so the mask changes no byte.
                self.sysex.clear();
                self.sysex
                    .extend(payload.bytes().iter().copied().map(U7::masked));
                return match port.send_sysex(&self.sysex) {
                    Ok(()) => Some(sysex_bound(framed)),
                    Err(_) => {
                        self.lose(Losses::lost(packets));
                        None
                    }
                };
            }
            Wire::Nothing => {
                if is_sysex {
                    self.joined += 1;
                }
                let dropped = self.writer.dropped();
                let fresh = dropped.saturating_sub(self.dropped_counted);
                if fresh != Losses::ZERO {
                    // A message past `sysex_capacity` was taken and is not sent.
                    self.lose(fresh);
                    self.dropped_counted = dropped;
                    self.joined = 0;
                }
                Ok(())
            }
        };
        if written.is_err() {
            self.lose(Losses::lost(1));
        }
        None
    }

    /// Counts `losses` taken and not sent, here and in what `close` reports.
    fn lose(&self, losses: Losses) {
        self.outgoing.lose(losses);
        self.sink.lose(losses);
    }

    /// Ends the output on `error`, the first it has.
    fn fail(&mut self, error: Error) {
        self.sink.fail(error.clone());
        self.failure.get_or_insert(error);
    }

    /// Discards what is waiting, counts it lost, and closes the port. The release is given to the
    /// handle that waits for it.
    fn finish(&mut self) -> Poll {
        let waiting = self.outgoing.discard();
        let current = self.sending.abandon();
        // The packets of a System Exclusive message that was being joined are taken and not sent.
        let joined = usize::try_from(std::mem::take(&mut self.joined)).unwrap_or(usize::MAX);
        let lost = waiting + current + joined;
        if lost > 0 {
            self.lose(Losses::lost(lost as u64));
        }
        let closed = match self.port.take() {
            Some(port) => port.close().map_err(os),
            None => Ok(()),
        };
        self.outgoing.release(match self.failure.take() {
            Some(error) => Err(error),
            None => closed,
        });
        ControlFlow::Break(())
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
    shared: Shared,
    context: Context,
}

impl OutputInterface for Output {
    /// Schedules `packets` for now: the whole messages the schedule has room for. A message the
    /// schedule has no room for, and what follows it, is not taken.
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        let now = self.context.now();
        match self.outgoing.push_prefix(now, packets) {
            Ok(taken) => {
                self.shared.wake_or_fail(&self.context);
                if taken < packets.len() {
                    return Err(Error::WouldBlock { taken });
                }
                Ok(())
            }
            Err(_) => Err(Error::Closed),
        }
    }

    /// Schedules `packets` for `at`, all of them or none.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        match self.outgoing.push(at, packets) {
            Ok(()) => {
                self.shared.wake_or_fail(&self.context);
                Ok(())
            }
            Err(Refusal::Full) => Err(TrySendError::Full(())),
            Err(Refusal::Ended) => Err(TrySendError::Disconnected(())),
        }
    }

    /// The packets this crate holds for their time.
    fn scheduled(&self) -> usize {
        self.outgoing.len()
    }

    /// Waits for the thread to send what is scheduled, at most the client's close timeout, and to
    /// release the port.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled at the bound: they are discarded, and
    /// counted in `unsent` and in the error. The error that ended the output, or the port's own refusal to close.
    fn close(&self) -> Result<(), Error> {
        let timeout = self.context.settings().close_timeout;
        let lost_before = self.outgoing.lost();
        self.outgoing.request(Closing::AfterSending);
        self.shared.wake_or_fail(&self.context);
        match self.outgoing.wait_released(timeout) {
            Some(result) => result,
            None => {
                // The thread discards what is left and counts it; the count is read once it has.
                self.outgoing.request(Closing::Now);
                self.shared.wake_or_fail(&self.context);
                let _ = self.outgoing.wait_released(timeout);
                let lost = self.outgoing.lost().saturating_sub(lost_before);
                Err(Error::timed_out("the scheduled packets to be sent").with_unsent(lost))
            }
        }
    }
}

impl Drop for Output {
    /// Has the thread discard what is scheduled and release the port, without waiting for it. The
    /// thread counts what it discarded, which is not readable after a drop; `close` reports it.
    fn drop(&mut self) {
        self.outgoing.request(Closing::Now);
        self.shared.wake_or_fail(&self.context);
    }
}

/// Opens `port`, and hands it to the thread.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone or has moved, [`Error::ResourceBusy`] if another
/// application holds it, and [`Error::Os`] for the call of winmm that failed.
pub(super) fn open_output(
    shared: &Shared,
    context: &Context,
    listed: &Port,
    sink: OutputSink,
) -> Result<Output, Error> {
    let handle = listed.id;
    let port = shared.output_port(handle).ok_or(Error::NotFound(handle))?;
    let opened = match tutti_winmm::Output::open(&port) {
        // The list moved between the look and the open: look again, once, and open what the port
        // is now.
        Err(tutti_winmm::Error::PortMoved { .. }) => {
            shared.look(context);
            let port = shared.output_port(handle).ok_or(Error::NotFound(handle))?;
            tutti_winmm::Output::open(&port)
        }
        opened => opened,
    }
    .map_err(|error| error::open(error, handle))?;
    let outgoing = Arc::new(Outgoing::new(context.settings().scheduled_capacity));
    let sysex_capacity = context.settings().sysex_capacity;
    let writer = Writer::new(sysex_capacity);
    let output = ThreadOutput {
        port: Some(opened),
        sending: Sending::new(Arc::clone(&outgoing)),
        outgoing: Arc::clone(&outgoing),
        sink,
        writer,
        sysex: Vec::with_capacity(sysex_capacity),
        joined: 0,
        dropped_counted: Losses::ZERO,
        failure: None,
    };
    // A thread that has ended gives the output back, which is let go here: nothing would send for it.
    if shared.add_output(output).is_err() {
        return Err(Error::Closed);
    }
    shared.wake_or_fail(context);
    Ok(Output {
        outgoing,
        shared: shared.clone(),
        context: context.clone(),
    })
}
