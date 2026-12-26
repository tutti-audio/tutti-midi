//! An input: the driver's callback fills the input's queue.

use std::io;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tutti_rt_lock::Mutex;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Message, Ump};
use tutti_winmm::Event;

use super::client::Shared;
use super::error::{self, close_input_error};
use super::port_start::PortStart;
use crate::custom::{Context, InputInterface, InputSink};
use crate::midi1::{GROUP, Reader};
use crate::{Arrival, Error, Port};

/// The backend half of an input: the open port. Dropping it closes the port without waiting for the
/// driver to confirm; [`close`](InputInterface::close) waits. The client's close lets go of it too,
/// which frees the port for other applications.
#[derive(Debug)]
pub(crate) struct Input {
    /// Behind a lock, which makes the input `Sync`: the binding's port is `Send` and one thread
    /// uses it at a time, and only a close or a drop uses it.
    port: Mutex<Option<tutti_winmm::Input>>,
    /// How long a close waits for the driver:
    /// [`Settings::close_timeout`](crate::custom::Settings::close_timeout).
    close_timeout: Duration,
}

impl InputInterface for Input {
    /// Closes the port and waits, for the bound the application gave, for the driver to confirm.
    /// What arrived before is still to be read.
    fn close(&self) -> Result<(), Error> {
        let port = self.port.lock().take();
        match port {
            Some(port) => port.close(self.close_timeout).map_err(close_input_error),
            None => Ok(()),
        }
    }

    fn release(&self) {
        let port = self.port.lock().take();
        drop(port);
    }
}

/// What the driver's callback owns: where it delivers, the time it places a stamp by, and the
/// reader that joins the bytes of System Exclusive messages. The time is set right before the port
/// starts, which is what the driver counts its stamps from; no event comes before it.
struct Delivery {
    sink: InputSink,
    started: Arc<OnceLock<Instant>>,
    /// Made of `started` by the first event.
    port_start: Option<PortStart>,
    reader: Reader,
}

impl Delivery {
    /// One event of the driver's: its packets are queued with the time they arrived, an invalid
    /// message is counted lost, and the port closing ends the input.
    fn deliver(&mut self, event: Event<'_>) {
        // An input its application closed, or the client closed, takes nothing more.
        if self.sink.is_closed() {
            return;
        }
        let now = self.sink.now();
        let started = &self.started;
        let port_start = &mut self.port_start;
        let mut arrival = |at| {
            port_start
                .get_or_insert_with(|| PortStart::new(*started.get().unwrap_or(&now)))
                .arrival(at, now)
        };
        let sink = &self.sink;
        let mut queued = true;
        match event {
            Event::ChannelVoice {
                channel,
                message,
                timestamp,
            } => {
                let at = arrival(timestamp);
                sink.push(Arrival::new(
                    Ump::from(Message::midi1(channel, message)),
                    at,
                ));
            }
            Event::System { message, timestamp } => {
                let at = arrival(timestamp);
                sink.push(Arrival::new(Ump::from(Message::System(GROUP, message)), at));
            }
            Event::Long { data, timestamp } => {
                let at = arrival(timestamp);
                queued = false;
                self.reader.push(data, |ump| {
                    sink.push(Arrival::new(ump, at));
                    queued = true;
                });
            }
            Event::Error { .. } => sink.lose(Losses::lost(1)),
            Event::LongError { .. } => {
                // What the driver recorded of a broken message is not read, and what was read of
                // the message before it is forgotten.
                self.reader.reset();
                sink.lose(Losses::lost(1));
            }
            Event::Closed => {
                sink.fail(Error::from_os_call(
                    "MIM_CLOSE",
                    None,
                    io::Error::other("the driver closed the port"),
                ));
            }
            // An event the binding names after this one was written is not music.
            _ => queued = false,
        }
        if queued {
            sink.notify();
        }
    }
}

/// Opens the port `handle` names, and starts it.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone or has moved, [`Error::ResourceBusy`] if another
/// application holds it, and [`Error::Os`] for the call of winmm that failed.
pub(super) fn open_input(
    shared: &Shared,
    context: &Context,
    listed: &Port,
    sink: InputSink,
) -> Result<Input, Error> {
    let handle = listed.id;
    let port = shared.input_port(handle).ok_or(Error::NotFound(handle))?;
    let started = Arc::new(OnceLock::new());
    let delivery = || {
        let mut delivery = Delivery {
            sink: sink.clone(),
            started: Arc::clone(&started),
            port_start: None,
            reader: Reader::new(),
        };
        move |event: Event<'_>| delivery.deliver(event)
    };
    let mut opened = match tutti_winmm::Input::open(&port, delivery()) {
        // The list moved between the look and the open: look again, once, and open what the port
        // is now.
        Err(tutti_winmm::Error::PortMoved { .. }) => {
            shared.relist(context);
            let port = shared.input_port(handle).ok_or(Error::NotFound(handle))?;
            tutti_winmm::Input::open(&port, delivery())
        }
        opened => opened,
    }
    .map_err(|error| error::open_error(error, handle))?;
    // The driver's stamps count from the start, so the clock is read right before it.
    started.get_or_init(|| sink.now());
    opened
        .start()
        .map_err(|error| error::open_error(error, handle))?;
    Ok(Input {
        port: Mutex::new(Some(opened)),
        close_timeout: context.settings().close_timeout,
    })
}

#[cfg(test)]
mod tests;
