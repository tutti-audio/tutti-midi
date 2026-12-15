//! Reading a sequencer port: opening an input, and the thread's read of it.

use std::os::fd::OwnedFd;
use std::sync::Arc;

use tutti_alsa::{Client, Event, PortCaps, PortType, Queue, UmpVersion};
use tutti_rt_lock::Mutex;

use super::client::{Own, client_name};
use super::clock::pair;
use super::os_error;
use super::poll::ErrorRun;
use super::ports::address_of;
use super::watch::descriptors_of;
use crate::client::{Core, Status};
use crate::input::InputState;
use crate::pairing::Arrivals;
use crate::{Arrival, Error, Port};
use tutti_ump::stream::Protocol;

/// The most events one wake reads from one input.
pub(super) const MAX_READ_EVENTS: usize = 4096;

/// An open client with the queue its port reads timestamps from. It is shared by the thread,
/// which reads, and by a [`Published`](crate::Published)'s sender, which sends; each holds the
/// lock for one call.
#[derive(Debug)]
pub(super) struct Seq {
    pub(super) client: Client,
    pub(super) queue: Queue,
    /// The client is this crate's until it closes: declared after the client, so it is removed
    /// from the set when the client is gone.
    _own: Own,
}

impl Seq {
    pub(super) fn new(client: Client, queue: Queue, own: Own) -> Self {
        Self {
            client,
            queue,
            _own: own,
        }
    }
}

/// The version a client is opened in for a port in `protocol`: the protocol in use, so the kernel
/// converts nothing the port speaks natively, and a legacy source arrives as MIDI 1.0 UMP.
pub(super) fn version_for(protocol: Protocol) -> UmpVersion {
    match protocol {
        Protocol::Midi2 => UmpVersion::Midi2,
        _ => UmpVersion::Midi1,
    }
}

/// An input the thread reads.
#[derive(Debug)]
pub(crate) struct Registered {
    seq: Arc<Mutex<Seq>>,
    /// The client's input descriptors, duplicated: the thread polls these without the lock.
    pub(super) descriptors: Vec<OwnedFd>,
    pub(super) state: Arc<InputState>,
    arrivals: Arrivals,
    errors: ErrorRun,
}

impl Registered {
    pub(super) fn new(
        seq: Arc<Mutex<Seq>>,
        descriptors: Vec<OwnedFd>,
        state: Arc<InputState>,
    ) -> Self {
        Self {
            seq,
            descriptors,
            state,
            arrivals: Arrivals::default(),
            errors: ErrorRun::default(),
        }
    }

    /// Reads what the client holds, at most [`MAX_READ_EVENTS`] events, and queues the arrivals.
    /// Returns whether anything was queued or the input ended, which the hook is called for.
    ///
    /// An overrun of the sequencer's input FIFO counts one loss and goes on (alsa-lib clears it).
    /// An event that is no packet is not music and is skipped. A client whose reads keep
    /// failing, [`MAX_DRAIN_ERRORS`](super::poll::MAX_DRAIN_ERRORS) in a row, ends the input.
    pub(super) fn read(&mut self, core: &Core) -> bool {
        let mut delivered = false;
        for _ in 0..MAX_READ_EVENTS {
            let mut seq = self.seq.lock();
            let read = seq.client.read_event();
            match read {
                Ok(None) => break,
                Ok(Some(Event::Ump { ump, timestamp, .. })) => {
                    self.errors.read();
                    let now = core.clock.now();
                    let at = match timestamp {
                        Some(stamp) => {
                            let Seq { client, queue, .. } = &mut *seq;
                            self.arrivals
                                .at(stamp, now, || pair(core.clock, queue, client))
                        }
                        // A port that is not timestamping: the read is the best there is.
                        None => self.arrivals.unstamped(now),
                    };
                    drop(seq);
                    self.state.arrivals.push(Arrival { ump, at });
                    delivered = true;
                }
                // A subscription, an announcement or another sequencer event is not music.
                Ok(Some(_)) => self.errors.read(),
                Err(error) if error.overrun() => {
                    self.state.arrivals.lose(1);
                    delivered = true;
                }
                Err(error) if error.raw_os_error().is_none() => {
                    // An event whose address is no address: unreadable, not a failure of the client.
                    self.state.arrivals.lose(1);
                    delivered = true;
                }
                Err(error) => {
                    if self.errors.failed() {
                        drop(seq);
                        self.state.status.fail(os_error(error));
                        return true;
                    }
                }
            }
        }
        delivered
    }
}

/// The backend half of an input: releasing it. Dropping it closes the input's state and wakes the
/// thread, which lets go of the client; the client's descriptors close with it.
#[derive(Debug)]
pub(crate) struct Input {
    core: Arc<Core>,
    status: Arc<Status>,
}

impl Input {
    pub(super) fn new(core: Arc<Core>, status: Arc<Status>) -> Self {
        Self { core, status }
    }

    /// Releases the input. Closing a sequencer client has no result.
    pub(crate) fn close(self) -> Result<(), Error> {
        Ok(())
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.status.close();
        self.core.platform.wake();
    }
}

/// Opens a client, subscribes it to `port`, and hands it to the thread.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone, [`Error::ResourceBusy`] if another client holds it,
/// and [`Error::Os`] for the call of alsa-lib that failed.
pub(crate) fn open_input(
    core: &Arc<Core>,
    port: &Port,
    state: &Arc<InputState>,
) -> Result<Input, Error> {
    let source = address_of(port.handle).ok_or(Error::NotFound(port.handle))?;
    let client = Client::open(
        &client_name(&core.settings.name, " in"),
        version_for(port.protocol),
    )
    .map_err(os_error)?;
    // Ours before it has a port another client could list.
    let own = core.platform.own(client.id());
    // Not subscribable by others: this input is no port to connect to, and is never listed as
    // one. This client makes its own subscription, which needs no such capability.
    let local = client
        .open_port(
            &core.settings.name,
            PortCaps::WRITE,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .map_err(os_error)?;
    // The kernel stamps each event as it delivers it, so the time an event is given is when it
    // arrived, not when the thread got round to reading it.
    let queue = client.set_port_timestamping(local).map_err(os_error)?;
    client
        .connect_from(local, source)
        .map_err(|error| super::output::subscription_error(error, port.handle))?;
    let descriptors = descriptors_of(&client)?;
    let seq = Arc::new(Mutex::new(Seq::new(client, queue, own)));
    core.watch_port(port.handle, &state.status);
    core.platform
        .register(Registered::new(seq, descriptors, Arc::clone(state)));
    Ok(Input::new(Arc::clone(core), Arc::clone(&state.status)))
}

#[cfg(test)]
mod tests;
