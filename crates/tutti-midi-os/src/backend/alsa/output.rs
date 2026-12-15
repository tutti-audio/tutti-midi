//! Sending UMP to a sequencer port.
//!
//! The output never waits: its client is non-blocking, so a destination with no room refuses the
//! send. A message of several packets is sent packet by packet, and only the destination filling
//! up between two of its packets cuts it.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_alsa::{Client, PortCaps, PortId, PortType};
use tutti_rt_lock::Mutex;
use tutti_ump::assembler::message_len;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::client::client_name;
use super::clock::pair;
use super::input::{Seq, version_for};
use super::os_error;
use super::ports::address_of;
use crate::client::Core;
use crate::output::OutputState;
use crate::{Error, Port, PortHandle};

/// `EBUSY`: another client holds what was asked for.
const EBUSY: i32 = 16;
/// `ENOENT` and `ENXIO`: the client or port is not there.
const GONE: [i32; 2] = [2, 6];

/// The backend half of an output: the client, its port and its queue.
#[derive(Debug)]
pub(crate) struct Output {
    seq: Arc<Mutex<Seq>>,
    port: PortId,
}

/// The error of a subscription alsa-lib refused: another client holds the port, or the port went
/// away between the listing and the call.
pub(super) fn subscription_error(error: tutti_alsa::Error, handle: PortHandle) -> Error {
    match error.raw_os_error() {
        Some(code) if code == -EBUSY => Error::ResourceBusy,
        Some(code) if GONE.iter().any(|gone| code == -gone) => Error::NotFound(handle),
        _ => os_error(error),
    }
}

impl Output {
    pub(super) fn new(seq: Arc<Mutex<Seq>>, port: PortId) -> Self {
        Self { seq, port }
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
        let Seq { client, queue, .. } = &mut *guard;
        match client.output_free() {
            Ok(free) if free >= packets.len() => {}
            Ok(_) => return Err(TrySendError::Full(())),
            Err(error) => {
                state.status.fail(os_error(error));
                return Err(TrySendError::Disconnected(()));
            }
        }
        // Read afresh for each call: the two clocks do not keep step.
        let Some(pairing) = pair(core.clock, queue, client) else {
            return Err(TrySendError::Full(()));
        };
        let Some(departure) = pairing.departure(at) else {
            return Err(TrySendError::Full(()));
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
            return Ok(());
        }
        Ok(())
    }

    /// The kernel's queue holds scheduled packets, not this crate.
    pub(crate) fn scheduled(&self) -> usize {
        0
    }

    /// Releases the client. Closing a sequencer client has no result.
    pub(crate) fn close(self) -> Result<(), Error> {
        Ok(())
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
    client
        .connect_to(local, dest)
        .map_err(|error| subscription_error(error, port.handle))?;
    // The queue that holds scheduled packets: a queue the client never created is refused a
    // scheduled send.
    let queue = client.start_queue().map_err(os_error)?;
    core.watch_port(port.handle, &state.status);
    Ok(Output::new(
        Arc::new(Mutex::new(Seq::new(client, queue, own))),
        local,
    ))
}

#[cfg(test)]
mod tests;
