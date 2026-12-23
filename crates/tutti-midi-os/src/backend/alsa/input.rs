//! Reading a sequencer port: opening an input, and the thread's read of it.

use std::io;
use std::sync::Arc;

use tutti_alsa::{Client, Event, PortCaps, PortType};
use tutti_rt_lock::Mutex;
use tutti_ump::tutti_units::Losses;

use super::announce::descriptors_of;
use super::client::Shared;
use super::clock::pair;
use super::error::os_error;
use super::listing::{live_identity, port_address};
use super::own::client_name;
use super::poll::{Poller, Readiness};
use super::read_failures::ReadFailures;
use super::seq_client::{SeqClient, version_for};
use crate::custom::{Context, InputInterface, InputSink, VirtualEndpointInterface};
use crate::one_shot::OneShot;
use crate::pairing::Arrivals;
use crate::{Arrival, Error, Port};

/// The most events one turn of the thread reads from one input.
pub(super) const MAX_READ_EVENTS: usize = 4096;

/// An input the thread reads.
#[derive(Debug)]
pub(crate) struct ThreadInput {
    seq: Arc<Mutex<SeqClient>>,
    pub(super) sink: InputSink,
    /// The token its descriptors are waited on under.
    pub(super) token: u64,
    /// What the last wait found on its descriptors.
    pub(super) readiness: Readiness,
    /// Whether the last read stopped at its cap: alsa-lib may hold more that no descriptor shows.
    pub(super) buffered: bool,
    arrivals: Arrivals,
    failures: ReadFailures,
}

impl ThreadInput {
    /// Waits on the client's descriptors, each reported as this input's token.
    pub(super) fn add_to(&self, poller: &Poller) -> io::Result<()> {
        self.seq
            .lock()
            .descriptors()
            .iter()
            .try_for_each(|descriptor| poller.add(descriptor, self.token))
    }

    /// Stops waiting on the client's descriptors.
    pub(super) fn remove_from(&self, poller: &Poller) {
        for descriptor in self.seq.lock().descriptors() {
            poller.remove(descriptor);
        }
    }

    pub(super) fn new(seq: Arc<Mutex<SeqClient>>, sink: InputSink) -> Self {
        Self {
            seq,
            sink,
            token: 0,
            readiness: Readiness::Idle,
            buffered: false,
            arrivals: Arrivals::default(),
            failures: ReadFailures::default(),
        }
    }

    /// Reads what the client holds, at most `cap` events, and queues the arrivals. Returns whether
    /// anything was queued or the input ended, which the hook is called for. When the read stops
    /// at its cap, [`buffered`](Self::buffered) says the rest is to be read at the next turn,
    /// without waiting for a descriptor: alsa-lib holds events no descriptor shows.
    ///
    /// An overrun of the sequencer's input FIFO counts one loss and goes on (alsa-lib clears it).
    /// An event that is no packet is not music and is skipped. A client whose reads keep
    /// failing, [`MAX_READ_FAILURES`](super::read_failures::MAX_READ_FAILURES) in a row, ends the
    /// input.
    pub(super) fn read(&mut self, cap: usize) -> bool {
        let mut delivered = false;
        self.buffered = false;
        for _ in 0..cap {
            let mut seq = self.seq.lock();
            let result = seq.client.read_event();
            match result {
                Ok(None) => return delivered,
                Ok(Some(Event::Ump { ump, timestamp, .. })) => {
                    self.failures.record_success();
                    let now = self.sink.now();
                    let at = match timestamp {
                        Some(stamp) => {
                            let SeqClient { client, queue, .. } = &mut *seq;
                            let sink = &self.sink;
                            self.arrivals
                                .arrival(stamp, now, || pair(|| sink.now(), queue, client).ok())
                        }
                        // A port that is not timestamping: the read is the best there is.
                        None => now,
                    };
                    drop(seq);
                    self.sink.push(Arrival::new(ump, at));
                    delivered = true;
                }
                // A subscription, an announcement or another sequencer event is not music.
                Ok(Some(_)) => self.failures.record_success(),
                Err(error) if error.is_overrun() => {
                    self.sink.lose(Losses::lost(1));
                    delivered = true;
                }
                Err(error) if error.raw_os_error().is_none() => {
                    // An event whose address is no address: unreadable, not a failure of the
                    // client.
                    self.sink.lose(Losses::lost(1));
                    delivered = true;
                }
                Err(error) => {
                    if self.failures.record_failure() {
                        drop(seq);
                        // The sink calls the hook for the end.
                        self.sink.fail(os_error(error));
                        return delivered;
                    }
                }
            }
        }
        self.buffered = true;
        delivered
    }
}

/// The backend half of an input: releasing it. Dropping it wakes the thread, which lets go of the
/// client once the input's state is closed; [`close`](InputInterface::close) waits for that.
#[derive(Debug)]
pub(crate) struct Input {
    shared: Shared,
    context: Context,
    one_shot: Arc<OneShot<()>>,
}

impl Input {
    pub(super) fn new(shared: Shared, context: Context, one_shot: Arc<OneShot<()>>) -> Self {
        Self {
            shared,
            context,
            one_shot,
        }
    }
}

impl InputInterface for Input {
    /// Releases the input and waits, for at most the client's close timeout, until the thread has
    /// let go of the sequencer client. Closing a sequencer client has no result of its own.
    fn close(&self) -> Result<(), Error> {
        self.shared.wake();
        if self.context.is_closed() {
            // No thread is left to take an input that was handed to it too late.
            drop(self.shared.take_pending());
        }
        if self
            .one_shot
            .wait(self.context.settings().close_timeout)
            .is_some()
        {
            Ok(())
        } else {
            Err(Error::timed_out("the sequencer client to be released"))
        }
    }
}

impl VirtualEndpointInterface for Input {
    /// Ends the Endpoint's sequencer client as [`InputInterface::close`] ends an input's.
    fn close(&self) -> Result<(), Error> {
        InputInterface::close(self)
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.shared.wake();
    }
}

/// Opens a client, subscribes it to `port`, and hands it to the thread.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone or is another's now, [`Error::ResourceBusy`] if another
/// client holds it, and [`Error::Os`] for the call of alsa-lib that failed.
pub(super) fn open_input(
    shared: &Shared,
    context: &Context,
    port: &Port,
    sink: InputSink,
) -> Result<Input, Error> {
    let source = port_address(port.id).ok_or(Error::NotFound(port.id))?;
    let client = Client::open(
        &client_name(&context.settings().name, " in"),
        version_for(port.protocol),
    )
    .map_err(os_error)?;
    // Ours before it has a port another client could list.
    let own = shared.own(client.id());
    // Not subscribable by others: this input is no port to connect to, and is never listed as
    // one. This client makes its own subscription, which needs no such capability.
    let local = client
        .open_port(
            &context.settings().name,
            PortCaps::WRITE,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .map_err(os_error)?;
    // The kernel stamps each event as it delivers it, so the time an event is given is when it
    // arrived, not when the thread got round to reading it.
    let queue = client.set_port_timestamping(local).map_err(os_error)?;
    let subscribed = client.connect_from(local, source);
    // The port may have gone, or its number been given to another client, since the listing. The
    // kernel refuses a port that is not there with `EINVAL`, as it does other calls, so the
    // sequencer is asked before the refusal is read.
    if live_identity(&client, source).as_ref() != Some(&port.identity) {
        let _ = client.disconnect_from(local, source);
        return Err(Error::NotFound(port.id));
    }
    subscribed.map_err(|error| super::error::subscription_error(error, port.id))?;
    let descriptors = descriptors_of(&client)?;
    let one_shot = Arc::new(OneShot::<()>::default());
    let seq = Arc::new(Mutex::new(SeqClient::new(
        client,
        queue,
        own,
        descriptors,
        Arc::clone(&one_shot),
    )));
    shared.register(ThreadInput::new(seq, sink));
    Ok(Input::new(shared.clone(), context.clone(), one_shot))
}

#[cfg(all(test, feature = "sequencer-tests"))]
mod tests;
