//! An input: a connection whose message handler fills the input's queue.

use std::sync::Arc;

use tutti_midi_services::{
    Connection, ConnectionSettings, EndpointDeviceEvent, Error as Binding, Message, Operation,
    TimestampFrequency,
};
use tutti_rt_lock::Mutex;

use super::client::Platform;
use super::clock::{pair, since_origin};
use super::error::map;
use crate::core::{Core, Release};
use crate::input_state::InputState;
use crate::pairing::Arrivals;
use crate::pairing::Pairing;
use crate::queue::Notify;
use crate::time::Clock;
use crate::{Arrival, Error, OsPortIdentity, Port};

/// The backend half of an input: the connection. Dropping it closes the connection; the handler
/// finishes the call it is in and is not called again. The client's close lets go of it too.
#[derive(Debug)]
pub(crate) struct Input {
    inner: Arc<Inner>,
}

/// What the input and its client share.
#[derive(Debug)]
struct Inner {
    connection: Mutex<Option<Connection>>,
    state: Arc<InputState>,
}

impl Release for Inner {
    fn release(&self) {
        self.state.status.close();
        let connection = self.connection.lock().take();
        drop(connection);
    }
}

impl Input {
    /// Closes the connection, and returns how that went. What arrived before is still to be read.
    pub(crate) fn close(self) -> Result<(), Error> {
        self.inner.state.status.close();
        let connection = self.inner.connection.lock().take();
        match connection {
            Some(connection) => connection
                .close()
                .map_err(|error| map(Operation::DisconnectEndpointConnection, error)),
            None => Ok(()),
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.inner.state.status.close();
    }
}

/// What the message handler owns: where it delivers, the clock it places a stamp by, and how it
/// pairs the service's clock with the client's.
struct Delivery<P> {
    state: Arc<InputState>,
    notify: Option<Notify>,
    clock: Clock,
    frequency: TimestampFrequency,
    arrivals: Arrivals,
    /// Reads the service's clock between two readings of the client's.
    pair: P,
}

impl<P: FnMut() -> Option<Pairing>> Delivery<P> {
    /// One message the service delivered, or why there is none: it is queued with the time it
    /// arrived, or counted lost. An input its application closed, or the client, takes nothing more.
    fn deliver(&mut self, message: Result<Message, Binding>) {
        if self.state.status.is_closed() {
            return;
        }
        match message {
            Ok(message) => {
                let now = self.clock.now();
                let at = match since_origin(self.frequency, message.timestamp) {
                    Some(stamp) => self.arrivals.at(stamp, now, &mut self.pair),
                    None => self.arrivals.unstamped(now),
                };
                self.state.arrivals.push(Arrival {
                    ump: message.ump,
                    at,
                });
            }
            // A message that was delivered and could not be read is a message lost.
            Err(_) => self.state.arrivals.lose(1),
        }
        self.state.wake(self.notify.as_ref(), false);
    }
}

/// Opens a connection to the endpoint of `port`, which delivers to `state`.
///
/// The handle is noted as open on the port before it connects, so an endpoint that goes away while
/// it does ends it with [`Error::NotFound`].
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone, and [`Error::Os`] for the call of the API that failed.
pub(crate) fn open_input(
    core: &Arc<Core>,
    platform: &Platform,
    port: &Port,
    state: &Arc<InputState>,
) -> Result<Input, Error> {
    let OsPortIdentity::MidiServices(id) = &port.identity else {
        return Err(Error::NotFound(port.handle));
    };
    let started = platform.started()?;
    core.opened_on(port.handle, &state.status)?;
    let (clock, session, frequency) = (core.clock, Arc::clone(&started.session), started.frequency);
    let mut delivery = Delivery {
        state: Arc::clone(state),
        notify: core.settings.notify.clone(),
        clock,
        frequency,
        arrivals: Arrivals::default(),
        pair: move || pair(clock, &session, frequency),
    };
    let device = {
        let (state, notify, handle) =
            (Arc::clone(state), core.settings.notify.clone(), port.handle);
        move |event: EndpointDeviceEvent| {
            // The device went away: the watcher reports it too, and the first report ends the input.
            if matches!(event, EndpointDeviceEvent::Disconnected) {
                state.status.fail(Error::NotFound(handle));
                state.wake(notify.as_ref(), true);
            }
        }
    };
    let connection = started
        .session
        .connection(id)
        .settings(ConnectionSettings {
            // A connection that comes back is not the input that was open: the port has its
            // `Gone`, and a new open is the way back.
            auto_reconnect: false,
            ..ConnectionSettings::default()
        })
        .on_message(move |message| delivery.deliver(message))
        .on_device(device)
        .open()
        .map_err(|error| match error {
            // The service made no connection: there is no such endpoint any more.
            Binding::Refused { .. } => Error::NotFound(port.handle),
            other => map(Operation::CreateEndpointConnection, other),
        })?;
    let inner = Arc::new(Inner {
        connection: Mutex::new(Some(connection)),
        state: Arc::clone(state),
    });
    let release: Arc<dyn Release> = Arc::clone(&inner) as Arc<dyn Release>;
    core.release_on_close(&release);
    Ok(Input { inner })
}

#[cfg(test)]
mod tests;
