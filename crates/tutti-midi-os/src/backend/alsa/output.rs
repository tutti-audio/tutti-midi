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
use tutti_ump::assembler::message_len;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::clock::pair;
use super::os_error;
use super::own::client_name;
use super::ports::{address_of, live_identity};
use super::seq_client::{SeqClient, version_for};
use crate::core::Core;
use crate::latch::Latch;
use crate::output_state::OutputState;
use crate::{Error, Port};

/// How long [`Output::close`] sleeps between looks at the queue once the time of the last packet
/// it holds has passed.
const POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The backend half of an output: the client, its port and its queue.
///
/// Packets scheduled with [`send_at`](Self::send_at) wait in the sequencer's queue, which belongs
/// to the client: closing the client removes them. [`close`](Self::close) waits for the queue to
/// deliver them; dropping the output counts the ones it still holds in `unsent`.
#[derive(Debug)]
pub(crate) struct Output {
    seq: Arc<Mutex<SeqClient>>,
    port: PortId,
    core: Arc<Core>,
    state: Arc<OutputState>,
    /// The latest time any packet was scheduled for.
    latest: Mutex<Option<Instant>>,
}

impl Output {
    pub(super) fn new(
        seq: Arc<Mutex<SeqClient>>,
        port: PortId,
        core: Arc<Core>,
        state: Arc<OutputState>,
    ) -> Self {
        Self {
            seq,
            port,
            core,
            state,
            latest: Mutex::new(None),
        }
    }

    /// How many packets the queue holds, undelivered.
    fn queued(&self) -> Result<usize, Error> {
        let mut seq = self.seq.lock();
        let SeqClient { client, queue, .. } = &mut *seq;
        queue.events(client).map_err(os_error)
    }

    /// Sends `packets` now, a message at a time, until the destination has no room.
    ///
    /// A message the destination refuses whole is not taken, nor anything after it. One it took
    /// part of is taken (its head is out, and sending it again would double it) and the packets
    /// it did not take are counted lost.
    pub(crate) fn send(&self, state: &OutputState, packets: &[Ump]) -> Result<(), Error> {
        let seq = self.seq.lock();
        let mut taken = 0;
        while taken < packets.len() {
            let len = message_len(&packets[taken..], |ump| *ump).max(1);
            for (sent, packet) in packets[taken..taken + len].iter().enumerate() {
                let Err(error) = seq.client.send_to_subscribers(self.port, packet) else {
                    continue;
                };
                if sent > 0 {
                    state.lose(Losses::lost((len - sent) as u64));
                }
                return Err(if error.would_block() {
                    Error::WouldBlock {
                        taken: if sent == 0 { taken } else { taken + len },
                    }
                } else {
                    os_error(error)
                });
            }
            taken += len;
        }
        Ok(())
    }

    /// Schedules `packets` on the client's queue for `at`, which the kernel delivers by time.
    ///
    /// The whole call is refused when the client's output pool has no room for every packet,
    /// since each scheduled packet holds a cell of it until its time; nothing is scheduled then.
    pub(crate) fn send_at(
        &self,
        core: &Core,
        state: &OutputState,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<()>> {
        let mut guard = self.seq.lock();
        let SeqClient { client, queue, .. } = &mut *guard;
        match client.output_free() {
            Ok(free) if free >= packets.len() => {}
            Ok(_) => return Err(TrySendError::Full(())),
            Err(error) => {
                state.status.fail(os_error(error));
                return Err(TrySendError::Disconnected(()));
            }
        }
        // Read afresh for each call: the two clocks do not keep step.
        let departure = match pair(core.clock, queue, client) {
            Ok(pairing) => pairing.departure(at),
            Err(error) => {
                state.status.fail(os_error(error));
                return Err(TrySendError::Disconnected(()));
            }
        };
        for (sent, packet) in packets.iter().enumerate() {
            let Err(error) = client.send_to_subscribers_at(self.port, packet, queue, departure)
            else {
                continue;
            };
            if sent == 0 {
                return Err(if error.would_block() {
                    TrySendError::Full(())
                } else {
                    state.status.fail(os_error(error));
                    TrySendError::Disconnected(())
                });
            }
            // Part of the call is scheduled and cannot be taken back: the rest is lost, counted.
            state.lose(Losses::lost((packets.len() - sent) as u64));
            break;
        }
        let mut latest = self.latest.lock();
        *latest = Some(latest.map_or(at, |latest| latest.max(at)));
        Ok(())
    }

    /// The kernel's queue holds scheduled packets, not this crate.
    pub(crate) fn scheduled(&self) -> usize {
        0
    }

    /// Waits until the queue has delivered every packet scheduled, for at most the client's close
    /// timeout, and releases the client. The wait sleeps until the time of the last packet, which
    /// the queue delivers then, and looks at the queue after it.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still queued at the bound, which it counts; they are
    /// counted in `unsent` when the output drops, which follows. [`Error::Os`] if the queue cannot be read.
    pub(crate) fn close(self) -> Result<(), Error> {
        let timeout = self.core.settings.close_timeout;
        let started = web_time::Instant::now();
        let latest = *self.latest.lock();
        if let Some(latest) = latest {
            let due = latest.saturating_duration_since(self.core.clock.now());
            std::thread::sleep(due.min(timeout));
        }
        loop {
            let queued = self.queued()?;
            if queued == 0 {
                return Ok(());
            }
            let waited = web_time::Instant::now().saturating_duration_since(started);
            if waited >= timeout {
                return Err(Error::timed_out_unsent(
                    "the scheduled packets to be delivered",
                    Losses::lost(queued as u64),
                ));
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
            self.state.lose(Losses::lost(queued as u64));
        }
    }
}

/// Opens a client with a port subscribed to `port`.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone, [`Error::ResourceBusy`] if another client holds it,
/// and [`Error::Os`] for the call of alsa-lib that failed.
pub(crate) fn open_output(
    core: &Arc<Core>,
    port: &Port,
    state: &Arc<OutputState>,
) -> Result<Output, Error> {
    let dest = address_of(port.handle).ok_or(Error::NotFound(port.handle))?;
    // The client speaks the destination's protocol, so the kernel converts nothing the port
    // speaks natively. Whether the kernel converts for a legacy destination is the receiver's
    // flag, so this crate refuses a packet a MIDI 1.0 port cannot take itself.
    let client = Client::open(
        &client_name(&core.settings.name, " out"),
        version_for(port.protocol),
    )
    .map_err(os_error)?;
    let own = core.platform.own(client.id());
    // Not subscribable by others, so never listed as a port; this client subscribes its own
    // port to the destination.
    let local = client
        .open_port(
            &core.settings.name,
            PortCaps::READ,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .map_err(os_error)?;
    core.opened_on(port.handle, &state.status)?;
    client
        .connect_to(local, dest)
        .map_err(|error| super::subscription_error(error, port.handle))?;
    // The number may have been given to another client between the listing and the subscription.
    if live_identity(&client, dest).as_ref() != Some(&port.identity) {
        let _ = client.disconnect_to(local, dest);
        return Err(Error::NotFound(port.handle));
    }
    // The queue that holds scheduled packets: a queue the client never created is refused a
    // scheduled send.
    let queue = client.start_queue().map_err(os_error)?;
    let seq = Arc::new(Mutex::new(SeqClient::new(
        client,
        queue,
        own,
        Arc::new(Latch::<()>::default()),
    )));
    Ok(Output::new(seq, local, Arc::clone(core), Arc::clone(state)))
}

#[cfg(all(test, feature = "sequencer-tests"))]
mod tests;
