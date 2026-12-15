//! An output: a connection that sends, with the service holding what `send_at` schedules.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_midi_services::{Connection, Error as Binding, Operation};
use tutti_rt_lock::{Mutex, RwLock};
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use super::client::Platform;
use super::clock::{pair, ticks_at};
use super::error::map;
use super::scheduled::Scheduled;
use crate::batch::whole_messages;
use crate::core::{Core, Release};
use crate::output_state::OutputState;
use crate::{Error, OsPortIdentity, Port};

/// The backend half of an output: the connection, and what has been scheduled on it.
///
/// The service holds the packets of [`send_at`](Self::send_at) until their time, and this crate
/// cannot ask it what it holds, so the output keeps the times it scheduled. [`close`](Self::close)
/// waits for the latest of them; dropping the output discards what is still ahead, and counts it
/// in `unsent`, which a dropped output no longer lets anyone read.
#[derive(Debug)]
pub(crate) struct Output {
    link: Arc<Link>,
    platform: Platform,
    core: Arc<Core>,
    state: Arc<OutputState>,
}

/// What the output and its client share: the connection, which the client's close lets go of, and
/// the times scheduled on it.
#[derive(Debug)]
struct Link {
    /// Read for each send, taken when the output ends.
    connection: RwLock<Option<Connection>>,
    scheduled: Mutex<Scheduled>,
    core: Arc<Core>,
    state: Arc<OutputState>,
}

impl Release for Link {
    /// Closes the connection and counts as lost the packets still scheduled on it: the service
    /// discards them with the connection. It does nothing the second time.
    fn release(&self) {
        self.state.status.close();
        let connection = self.connection.write().take();
        if connection.is_some() {
            let ahead = self.scheduled.lock().ahead(self.core.clock.now());
            if ahead > 0 {
                self.state.lose(Losses::lost(ahead as u64));
            }
        }
        drop(connection);
    }
}

/// The most a call to the service carries, in words: what the service says now, or the error that
/// ends the output if it will not say.
fn limit(connection: &Connection) -> Result<usize, Error> {
    connection
        .max_words_per_transmission()
        .map(|words| usize::try_from(words).unwrap_or(usize::MAX))
        .map_err(|error| map(Operation::GetSupportedMaxMidiWordsPerTransmission, error))
}

fn words(ump: &Ump) -> usize {
    ump.words().len()
}

impl Output {
    /// Sends `packets` now, as many whole messages to a call as the service takes, until it has no
    /// room.
    ///
    /// A call the service refuses for room is not taken, nor anything after it, so `taken` counts
    /// whole messages.
    pub(crate) fn send(&self, state: &OutputState, packets: &[Ump]) -> Result<(), Error> {
        let guard = self.link.connection.read();
        let connection = guard.as_ref().ok_or(Error::Closed)?;
        let limit = limit(connection)?;
        let mut taken = 0;
        while taken < packets.len() {
            let call = whole_messages(&packets[taken..], limit, words);
            if call == 0 {
                // A message longer than one transmission can never be sent.
                return Err(Error::os(
                    Operation::SendMultipleMessagesWordArray.name(),
                    None,
                    Binding::TransmissionWordCountExceeded,
                ));
            }
            match connection.send_all(&packets[taken..taken + call]) {
                Ok(()) => taken += call,
                Err(Binding::BufferFull) => return Err(Error::WouldBlock { taken }),
                Err(Binding::Closed) => {
                    state.status.close();
                    return Err(Error::Closed);
                }
                Err(error) => {
                    return Err(map(Operation::SendMultipleMessagesWordArray, error));
                }
            }
        }
        Ok(())
    }

    /// Hands `packets` to the service for `at`, an instant of the client's clock, which it holds
    /// until then. A time that has come sends now.
    ///
    /// The whole call is refused, with nothing sent, when it is more than one transmission, when
    /// the service has no room, or when `at` is further ahead than the service schedules.
    pub(crate) fn send_at(
        &self,
        core: &Core,
        state: &OutputState,
        at: Instant,
        packets: &[Ump],
    ) -> Result<(), TrySendError<()>> {
        let guard = self.link.connection.read();
        let Some(connection) = guard.as_ref() else {
            return Err(TrySendError::Disconnected(()));
        };
        let end = |error: Error| {
            state.status.fail(error);
            TrySendError::Disconnected(())
        };
        let limit = limit(connection).map_err(end)?;
        if packets.iter().map(words).sum::<usize>() > limit {
            return Err(TrySendError::Full(()));
        }
        let now = core.clock.now();
        let sent = if at <= now {
            connection.send_all(packets)
        } else {
            // Read afresh for each call: the two clocks do not keep step.
            let Ok(started) = self.platform.started() else {
                return Err(TrySendError::Disconnected(()));
            };
            let (session, frequency) = (&started.session, started.frequency);
            let ticks = pair(core.clock, session, frequency)
                .and_then(|pairing| ticks_at(frequency, pairing, at));
            match ticks {
                Some(ticks) => connection.send_all_at(ticks, packets),
                None => return Err(TrySendError::Full(())),
            }
        };
        match sent {
            Ok(()) => {
                self.link.scheduled.lock().add(at, packets.len(), now);
                Ok(())
            }
            Err(
                Binding::BufferFull
                | Binding::TimestampOutOfRange
                | Binding::TransmissionWordCountExceeded,
            ) => Err(TrySendError::Full(())),
            Err(Binding::Closed) => {
                state.status.close();
                Err(TrySendError::Disconnected(()))
            }
            Err(error) => Err(end(map(Operation::SendMultipleMessagesWordArray, error))),
        }
    }

    /// The service holds the scheduled packets, not this crate.
    pub(crate) fn scheduled(&self) -> usize {
        0
    }

    /// Waits until the time of the latest packet scheduled by the client's clock, at most the
    /// client's close timeout, then closes the connection. The service delivers a packet at its
    /// time on its own clock, which the pairing of the two follows to microseconds: the wait ends
    /// when the client's clock reaches the time, not when the service reports delivery, which it
    /// does not.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled at the bound, which it counts: the
    /// connection is closed anyway, and they are counted in `unsent` when the output drops, which
    /// follows. [`Error::Os`] if the connection will not close.
    pub(crate) fn close(self) -> Result<(), Error> {
        let timeout = self.core.settings.close_timeout;
        let now = self.core.clock.now();
        let latest = self.link.scheduled.lock().latest(now);
        let mut gave_up = None;
        if let Some(latest) = latest {
            let due = latest.saturating_duration_since(now);
            std::thread::sleep(due.min(timeout));
            if due > timeout {
                // What is still ahead of the clock when the wait ends is given up on, and is lost
                // with the connection.
                let ahead = self.link.scheduled.lock().ahead(self.core.clock.now());
                let lost = Losses::lost(ahead as u64);
                self.state.lose(lost);
                gave_up = Some(lost);
            }
        }
        self.state.status.close();
        let connection = self.link.connection.write().take();
        let closed = match connection {
            Some(connection) => connection
                .close()
                .map_err(|error| map(Operation::DisconnectEndpointConnection, error)),
            None => Ok(()),
        };
        if let Some(unsent) = gave_up {
            return Err(Error::timed_out_unsent(
                "the scheduled packets to be delivered",
                unsent,
            ));
        }
        closed
    }
}

impl Drop for Output {
    /// Closes the connection, without waiting: the packets still scheduled are discarded, because
    /// the service does not deliver what it holds for a connection that is closed. They are
    /// counted, though the count is not readable after a drop; `close` reports it.
    fn drop(&mut self) {
        self.link.release();
    }
}

/// Opens a connection to the endpoint of `port`, which only sends.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone, and [`Error::Os`] for the call of the API that failed.
pub(crate) fn open_output(
    core: &Arc<Core>,
    platform: &Platform,
    port: &Port,
    state: &Arc<OutputState>,
) -> Result<Output, Error> {
    let OsPortIdentity::MidiServices(id) = &port.identity else {
        return Err(Error::NotFound(port.handle));
    };
    core.opened_on(port.handle, &state.status)?;
    let connection =
        platform
            .started()?
            .session
            .connect_send_only(id)
            .map_err(|error| match error {
                // The service made no connection: there is no such endpoint any more.
                Binding::Refused { .. } => Error::NotFound(port.handle),
                other => map(Operation::CreateEndpointConnection, other),
            })?;
    let link = Arc::new(Link {
        connection: RwLock::new(Some(connection)),
        scheduled: Mutex::new(Scheduled::default()),
        core: Arc::clone(core),
        state: Arc::clone(state),
    });
    let release: Arc<dyn Release> = Arc::clone(&link) as Arc<dyn Release>;
    core.release_on_close(&release);
    Ok(Output {
        link,
        platform: platform.clone(),
        core: Arc::clone(core),
        state: Arc::clone(state),
    })
}
