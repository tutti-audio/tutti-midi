//! An output: a Core MIDI output port that sends to one destination, with Core MIDI holding what
//! `send_at` schedules.

use std::sync::mpsc::TrySendError;

use tutti_core_midi::{Destination, Endpoint, HostTime, Output, Timebase, find_destination};
use tutti_rt_lock::Mutex;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::client::os_error;
use super::input::not_found_or_os;
use super::list::{fits, prefix};
use super::listing::unique_id;
use crate::custom::{Context, OutputInterface, OutputSink};
use crate::pairing::Pairing;
use crate::scheduled::Scheduled;
use crate::{Error, OsPortIdentity, Port};

/// The backend half of an output: the port, the destination it sends to, and what has been
/// scheduled on it.
///
/// Core MIDI holds the packets of `send_at` until their time and cannot be asked for them, so the
/// output keeps the times it scheduled. `close` waits for the latest of them; dropping the output
/// unschedules what is still ahead and counts it in `unsent`, which a dropped output no longer lets
/// anyone read.
#[derive(Debug)]
pub(crate) struct CoreMidiOutput {
    /// Taken when the output ends.
    port: Mutex<Option<Output>>,
    destination: Endpoint<Destination>,
    /// The protocol of the lists sent: the one the port is in, and MIDI 2.0 where none is agreed.
    protocol: Protocol,
    timebase: Timebase,
    scheduled: Mutex<Scheduled>,
    context: Context,
    sink: OutputSink,
}

/// Opens an output to the destination of `port`.
///
/// # Errors
///
/// [`Error::NotFound`] if the destination is gone or is another's now, and [`Error::Os`] for the call
/// of Core MIDI that failed.
pub(super) fn open_output(
    client: tutti_core_midi::Client,
    context: &Context,
    port: &Port,
    sink: OutputSink,
) -> Result<CoreMidiOutput, Error> {
    if !matches!(port.identity, OsPortIdentity::CoreMidi(_)) {
        return Err(Error::NotFound(port.id));
    }
    let unique = unique_id(port.id).ok_or(Error::NotFound(port.id))?;
    let destination = find_destination(unique).map_err(|error| not_found_or_os(error, port))?;
    let timebase = Timebase::get().map_err(os_error)?;
    let name = format!("{} out", context.settings().name);
    let output = Output::new(client, &name).map_err(os_error)?;
    Ok(CoreMidiOutput {
        port: Mutex::new(Some(output)),
        destination,
        protocol: port.protocol.unwrap_or(Protocol::Midi2),
        timebase,
        scheduled: Mutex::new(Scheduled::default()),
        context: context.clone(),
        sink,
    })
}

impl CoreMidiOutput {
    /// The host time of the client's instant `at`, by a pairing of the two clocks read now: the time
    /// Core MIDI is asked to send at.
    fn host_time(&self, at: Instant) -> HostTime {
        let before = self.context.now();
        let os = self.timebase.duration(HostTime::now());
        let pairing = Pairing::midpoint(before, self.context.now(), os);
        self.timebase.host_time(pairing.departure(at))
    }

    /// Unschedules what the destination holds for a future time, and counts what was ahead as lost.
    ///
    /// `MIDIFlushOutput` takes the destination and has no narrower scope: Apple's header says all pending
    /// MIDI events scheduled to be sent to that destination are unscheduled, so what another client
    /// scheduled to the same destination is cancelled with ours. It is called only when this output has
    /// packets ahead.
    fn unschedule(&self) {
        let ahead = self.scheduled.lock().ahead(self.context.now());
        if ahead > 0 {
            // A flush that fails leaves them scheduled: they are counted lost all the same, since
            // the output is going.
            let _ = self.destination.flush_output();
            self.sink.lose(Losses::lost(ahead as u64));
        }
    }
}

impl OutputInterface for CoreMidiOutput {
    /// Sends `packets` now, as one event list of whole messages for each call of Core MIDI the
    /// 65 536 bytes of a list make necessary.
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        let mut guard = self.port.lock();
        let Some(port) = guard.as_mut() else {
            return Err(Error::Closed);
        };
        let mut taken = 0;
        while taken < packets.len() {
            let call = prefix(&packets[taken..]);
            if call == 0 {
                // A message longer than one event list can never be sent.
                return Err(Error::backend_mistake(
                    "a message longer than one Core MIDI event list".to_owned(),
                ));
            }
            port.send(
                &self.destination,
                self.protocol,
                &packets[taken..taken + call],
            )
            .map_err(os_error)?;
            taken += call;
        }
        Ok(())
    }

    /// Hands `packets` to Core MIDI for `at`, which holds them until then. A time that has come sends
    /// now. The whole call is refused, with nothing sent, when it is more than one event list.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        if !fits(packets) {
            return Err(TrySendError::Full(()));
        }
        let host = self.host_time(at);
        let now = self.context.now();
        let sent = {
            let mut guard = self.port.lock();
            let Some(port) = guard.as_mut() else {
                return Err(TrySendError::Disconnected(()));
            };
            port.send_at(&self.destination, self.protocol, host, packets)
        };
        match sent {
            Ok(()) => {
                self.scheduled.lock().add(at, packets.len(), now);
                Ok(())
            }
            Err(tutti_core_midi::Error::EventListFull) => Err(TrySendError::Full(())),
            // The lock of the port is let go: the hook the end calls is the application's.
            Err(error) => {
                self.sink.fail(os_error(error));
                Err(TrySendError::Disconnected(()))
            }
        }
    }

    /// Core MIDI holds the scheduled packets, not this crate.
    fn scheduled(&self) -> usize {
        0
    }

    /// Waits until the time of the latest packet scheduled by the client's clock, at most the client's
    /// close timeout, then closes the port. Core MIDI delivers a packet at its time on the host clock,
    /// which the pairing of the two follows to microseconds: the wait ends when the client's clock
    /// reaches the time, not when Core MIDI reports delivery, which it does not.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled at the bound: they are unscheduled and
    /// counted, and the count is in the error.
    fn close(&self) -> Result<(), Error> {
        let finished = wait_for_schedule(&self.scheduled, &self.context, &self.sink, || {
            // A flush that fails leaves them scheduled: they are counted lost all the same.
            let _ = self.destination.flush_output();
        });
        let port = self.port.lock().take();
        drop(port);
        finished
    }

    /// Unschedules what is still ahead, counts it, and lets go of the port, without waiting.
    fn release(&self) {
        let port = self.port.lock().take();
        if port.is_some() {
            self.unschedule();
        }
        drop(port);
    }
}

impl Drop for CoreMidiOutput {
    fn drop(&mut self) {
        self.release();
    }
}

/// Waits until the time of the latest packet in `scheduled`, at most the close timeout, by the
/// client's clock: Core MIDI delivers a packet at its time and reports no delivery. At the bound it
/// calls `unschedule`, counts what was ahead as lost and says so.
///
/// # Errors
///
/// [`Error::TimedOut`] with the count in `unsent`, if packets are still scheduled at the bound.
pub(super) fn wait_for_schedule(
    scheduled: &Mutex<Scheduled>,
    context: &Context,
    sink: &OutputSink,
    unschedule: impl FnOnce(),
) -> Result<(), Error> {
    let timeout = context.settings().close_timeout;
    let now = context.now();
    let latest = scheduled.lock().latest(now);
    let Some(latest) = latest else {
        return Ok(());
    };
    let due = latest.saturating_duration_since(now);
    std::thread::sleep(due.min(timeout));
    if due <= timeout {
        return Ok(());
    }
    let ahead = scheduled.lock().ahead(context.now());
    unschedule();
    let lost = Losses::lost(ahead as u64);
    sink.lose(lost);
    Err(Error::timed_out("the scheduled packets to be delivered").with_unsent(lost))
}
