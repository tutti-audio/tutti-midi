//! Sending UMP to a sequencer port.
//!
//! The output never waits: its client is non-blocking, so a destination with no room refuses the
//! send. A message of several packets is sent packet by packet, and only the destination filling
//! up between two of its packets cuts it.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_alsa::{Client, PortCaps, PortId, PortType};
use tutti_rt_lock::Mutex;
use tutti_ump::assembler::messages;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::client::Shared;
use super::clock::pair;
use super::error::os_error;
use super::listing::{live_identity, port_address};
use super::own::client_name;
use super::seq_client::{SeqClient, version_for};
use crate::custom::{Context, OutputInterface, OutputSink};
use crate::one_shot::OneShot;
use crate::pairing::Departures;
use crate::{Error, Port};

/// How long [`Output::close`] sleeps between looks at the queue once the time of the last packet
/// it holds has passed.
const POLL_INTERVAL: Duration = Duration::from_millis(1);

/// Why a call to schedule took no packet.
enum ScheduleError {
    /// The queue has no room for the call.
    Full,
    /// The sequencer failed: the output ends with this.
    Failed(Error),
}

/// The backend half of an output: the client, its port and its queue.
///
/// Packets scheduled with [`send_at`](Self::send_at) wait in the sequencer's queue, which belongs
/// to the client: closing the client removes them. [`close`](Self::close) waits for the queue to
/// deliver them; dropping the output counts the ones it still holds in `unsent`.
#[derive(Debug)]
pub(crate) struct Output {
    seq: Arc<Mutex<SeqClient>>,
    port: PortId,
    context: Context,
    sink: OutputSink,
    departures: Mutex<Departures>,
    /// The latest time any packet was scheduled for.
    latest: Mutex<Option<Instant>>,
}

impl Output {
    pub(super) fn new(
        seq: Arc<Mutex<SeqClient>>,
        port: PortId,
        context: Context,
        sink: OutputSink,
    ) -> Self {
        Self {
            seq,
            port,
            context,
            sink,
            departures: Mutex::default(),
            latest: Mutex::new(None),
        }
    }

    /// How many packets the queue holds, undelivered.
    fn queued(&self) -> Result<usize, Error> {
        let mut seq = self.seq.lock();
        let SeqClient { client, queue, .. } = &mut *seq;
        queue.events(client).map_err(os_error)
    }

    /// The work of [`send_at`](OutputInterface::send_at), under the client's lock.
    fn schedule(&self, at: Instant, packets: &[Ump]) -> Result<(), ScheduleError> {
        let mut guard = self.seq.lock();
        let SeqClient { client, queue, .. } = &mut *guard;
        match client.output_free() {
            Ok(free) if free >= packets.len() => {}
            Ok(_) => return Err(ScheduleError::Full),
            Err(error) => return Err(ScheduleError::Failed(os_error(error))),
        }
        let departure = match pair(|| self.sink.now(), queue, client) {
            Ok(pairing) => self.departures.lock().departure(at, pairing),
            Err(error) => return Err(ScheduleError::Failed(os_error(error))),
        };
        for (sent, packet) in packets.iter().enumerate() {
            let Err(error) = client.send_to_subscribers_at(self.port, packet, queue, departure)
            else {
                continue;
            };
            if sent == 0 {
                return Err(if error.is_would_block() {
                    ScheduleError::Full
                } else {
                    ScheduleError::Failed(os_error(error))
                });
            }
            // Part of the call is scheduled and cannot be taken back: the rest is lost, counted.
            self.sink.lose(Losses::lost((packets.len() - sent) as u64));
            break;
        }
        let mut latest = self.latest.lock();
        *latest = Some(latest.map_or(at, |latest| latest.max(at)));
        Ok(())
    }
}

impl OutputInterface for Output {
    /// Sends `packets` now, a message at a time, until the destination has no room.
    ///
    /// A message the destination refuses whole is not taken, nor anything after it. One it took
    /// part of is taken (its head is out, and sending it again would double it) and the packets
    /// it did not take are counted lost. When that message is the last of the call, every packet
    /// is taken and the call is `Ok`.
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        let seq = self.seq.lock();
        let mut taken = 0;
        for message in messages(packets, |ump| *ump) {
            let len = message.len();
            for (sent, packet) in message.iter().enumerate() {
                let Err(error) = seq.client.send_to_subscribers(self.port, packet) else {
                    continue;
                };
                if sent > 0 {
                    self.sink.lose(Losses::lost((len - sent) as u64));
                }
                if !error.is_would_block() {
                    return Err(os_error(error));
                }
                // A message cut at the end of the call leaves no packet to send again.
                return if sent > 0 && taken + len == packets.len() {
                    Ok(())
                } else {
                    Err(Error::WouldBlock {
                        taken: if sent == 0 { taken } else { taken + len },
                    })
                };
            }
            taken += len;
        }
        Ok(())
    }

    /// Schedules `packets` on the client's queue for `at`, which the kernel delivers by time.
    ///
    /// The whole call is refused when the client's output pool has no room for every packet,
    /// since each scheduled packet holds a cell of it until its time; nothing is scheduled then.
    /// A failure of the sequencer ends the output after the lock of the client is let go: the hook
    /// the end calls is the application's.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        match self.schedule(at, packets) {
            Ok(()) => Ok(()),
            Err(ScheduleError::Full) => Err(TrySendError::Full(())),
            Err(ScheduleError::Failed(error)) => {
                self.sink.fail(error);
                Err(TrySendError::Disconnected(()))
            }
        }
    }

    /// The kernel's queue holds scheduled packets, not this crate.
    fn scheduled(&self) -> usize {
        0
    }

    /// Waits until the queue has delivered every packet scheduled, for at most the client's close
    /// timeout, and releases the client. The wait sleeps until the time of the last packet, which
    /// the queue delivers then, and looks at the queue after it.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still queued at the bound, which it counts; they are
    /// counted in `unsent` when the output drops, which follows. [`Error::Os`] if the queue cannot
    /// be read.
    fn close(&self) -> Result<(), Error> {
        let timeout = self.context.settings().close_timeout;
        let started = web_time::Instant::now();
        let latest = *self.latest.lock();
        if let Some(latest) = latest {
            let due = latest.saturating_duration_since(self.context.now());
            std::thread::sleep(due.min(timeout));
        }
        loop {
            let queued = self.queued()?;
            if queued == 0 {
                return Ok(());
            }
            let waited = web_time::Instant::now().saturating_duration_since(started);
            if waited >= timeout {
                return Err(Error::timed_out("the scheduled packets to be delivered")
                    .with_unsent(Losses::lost(queued as u64)));
            }
            std::thread::sleep(POLL_INTERVAL.min(timeout - waited));
        }
    }
}

impl Drop for Output {
    /// Counts the packets the queue still holds as lost: the client closes with the output, and
    /// its queue goes with it.
    fn drop(&mut self) {
        if let Ok(queued @ 1..) = self.queued() {
            self.sink.lose(Losses::lost(queued as u64));
        }
    }
}

/// Opens a client with a port subscribed to `port`.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone, [`Error::ResourceBusy`] if another client holds it,
/// and [`Error::Os`] for the call of alsa-lib that failed.
pub(super) fn open_output(
    shared: &Shared,
    context: &Context,
    port: &Port,
    sink: OutputSink,
) -> Result<Output, Error> {
    let dest = port_address(port.id).ok_or(Error::NotFound(port.id))?;
    let name = &context.settings().name;
    // The client speaks the destination's protocol, so the kernel converts nothing the port
    // speaks natively. Whether the kernel converts for a legacy destination is the receiver's
    // flag, so this crate refuses a packet a MIDI 1.0 port cannot take itself.
    let client =
        Client::open(&client_name(name, " out"), version_for(port.protocol)).map_err(os_error)?;
    let own = shared.own(client.id());
    // Not subscribable by others, so never listed as a port; this client subscribes its own
    // port to the destination.
    let local = client
        .open_port(
            name,
            PortCaps::READ,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .map_err(os_error)?;
    let subscribed = client.connect_to(local, dest);
    // The port may have gone, or its number been given to another client, since the listing. The
    // kernel refuses a port that is not there with `EINVAL`, as it does other calls, so the
    // sequencer is asked before the refusal is read.
    if live_identity(&client, dest).as_ref() != Some(&port.identity) {
        let _ = client.disconnect_to(local, dest);
        return Err(Error::NotFound(port.id));
    }
    subscribed.map_err(|error| super::error::subscription_error(error, port.id))?;
    // The queue that holds scheduled packets: a queue the client never created is refused a
    // scheduled send.
    let queue = client.start_queue().map_err(os_error)?;
    let seq = Arc::new(Mutex::new(SeqClient::new(
        client,
        queue,
        own,
        Vec::new(),
        Arc::new(OneShot::<()>::default()),
    )));
    Ok(Output::new(seq, local, context.clone(), sink))
}

#[cfg(all(test, feature = "sequencer-tests"))]
mod tests;
