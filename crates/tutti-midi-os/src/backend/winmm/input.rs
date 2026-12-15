//! An input: the driver's callback fills the input's queue.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use tutti_rt_lock::Mutex;
use tutti_winmm::Event;

use super::anchor::Anchor;
use super::client::Platform;
use super::error::{self, close_input};
use crate::core::{Core, Release};
use crate::input_state::InputState;
use crate::midi1::{Reader, channel_voice_ump, system_ump};
use crate::queue::Notify;
use crate::time::Clock;
use crate::{Arrival, Error, Port};

/// The backend half of an input: the open port. Dropping it closes the port without waiting for the
/// driver to confirm; [`close`](Self::close) waits. The client's close lets go of it too, which frees
/// the port for other applications.
#[derive(Debug)]
pub(crate) struct Input {
    inner: Arc<Inner>,
    /// How long a close waits for the driver: [`Builder::close_timeout`](crate::Builder::close_timeout).
    close_timeout: Duration,
}

/// What the input and its client share.
#[derive(Debug)]
struct Inner {
    /// Behind a lock, which makes the input `Sync`: the binding's port is `Send` and one thread
    /// uses it at a time, and only a close or a drop uses it.
    port: Mutex<Option<tutti_winmm::Input>>,
    state: Arc<InputState>,
}

impl Release for Inner {
    fn release(&self) {
        self.state.status.close();
        let port = self.port.lock().take();
        drop(port);
    }
}

impl Input {
    /// Closes the port and waits, for the bound the application gave, for the driver to confirm.
    /// What arrived before is still to be read.
    pub(crate) fn close(self) -> Result<(), Error> {
        self.inner.state.status.close();
        let port = self.inner.port.lock().take();
        match port {
            Some(port) => port.close(self.close_timeout).map_err(close_input),
            None => Ok(()),
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.inner.state.status.close();
    }
}

/// What the driver's callback owns: where it delivers, the time it places a stamp by, and the
/// reader that joins the bytes of System Exclusive messages.
struct Delivery {
    state: Arc<InputState>,
    notify: Option<Notify>,
    clock: Clock,
    anchor: Anchor,
    reader: Reader,
}

impl Delivery {
    /// One event of the driver's: its packets are queued with the time they arrived, an invalid
    /// message is counted lost, and the port closing ends the input.
    fn deliver(&mut self, event: Event<'_>) {
        // An input its application closed, or the client closed, takes nothing more.
        if self.state.status.is_closed() {
            return;
        }
        let now = self.clock.now();
        let state = &self.state;
        let mut queued = true;
        let ended = matches!(event, Event::Closed);
        match event {
            Event::ChannelVoice {
                channel,
                message,
                at,
            } => {
                let at = self.anchor.arrival(at, now);
                state.arrivals.push(Arrival {
                    ump: channel_voice_ump(channel, message),
                    at,
                });
            }
            Event::System { message, at } => {
                let at = self.anchor.arrival(at, now);
                state.arrivals.push(Arrival {
                    ump: system_ump(message),
                    at,
                });
            }
            Event::Long { data, at } => {
                let at = self.anchor.arrival(at, now);
                queued = false;
                self.reader.push(data, |ump| {
                    state.arrivals.push(Arrival { ump, at });
                    queued = true;
                });
            }
            Event::Error { .. } => state.arrivals.lose(1),
            Event::LongError { .. } => {
                // What the driver recorded of a broken message is not read, and what was read of
                // the message before it is forgotten.
                self.reader.reset();
                state.arrivals.lose(1);
            }
            Event::Closed => {
                state.status.fail(Error::os(
                    "MIM_CLOSE",
                    None,
                    io::Error::other("the driver closed the port"),
                ));
            }
            // An event the binding names after this one was written is not music.
            _ => queued = false,
        }
        if queued {
            self.state.wake(self.notify.as_ref(), ended);
        }
    }
}

/// Opens the port `handle` names, and starts it.
///
/// The handle is noted as open on the port before it connects, so a port that goes away while it
/// does ends it with [`Error::NotFound`].
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone or has moved, [`Error::ResourceBusy`] if another
/// application holds it, and [`Error::Os`] for the call of winmm that failed.
pub(crate) fn open_input(
    core: &Arc<Core>,
    platform: &Platform,
    listed: &Port,
    state: &Arc<InputState>,
) -> Result<Input, Error> {
    let handle = listed.handle;
    let port = platform.input_port(handle).ok_or(Error::NotFound(handle))?;
    core.opened_on(handle, &state.status)?;
    // The start is read just before the port starts, so no event is stamped before it.
    let delivery = || {
        let mut delivery = Delivery {
            state: Arc::clone(state),
            notify: core.settings.notify.clone(),
            clock: core.clock,
            anchor: Anchor::new(core.clock.now()),
            reader: Reader::new(),
        };
        move |event: Event<'_>| delivery.deliver(event)
    };
    let opened = match tutti_winmm::Input::open(&port, delivery()) {
        // The list moved between the look and the open: look again, once, and open what the port
        // is now.
        Err(tutti_winmm::Error::PortMoved { .. }) => {
            platform.look(core);
            let port = platform.input_port(handle).ok_or(Error::NotFound(handle))?;
            tutti_winmm::Input::open(&port, delivery())
        }
        opened => opened,
    }
    .map_err(|error| error::open(error, handle))?;
    let inner = Arc::new(Inner {
        port: Mutex::new(Some(opened)),
        state: Arc::clone(state),
    });
    let release: Arc<dyn Release> = Arc::clone(&inner) as Arc<dyn Release>;
    core.release_on_close(&release);
    Ok(Input {
        inner,
        close_timeout: core.settings.close_timeout,
    })
}

#[cfg(test)]
mod tests;
