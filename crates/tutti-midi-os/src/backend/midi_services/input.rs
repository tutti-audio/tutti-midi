//! An input: a connection whose message handler fills the input's queue.

use std::sync::Arc;

use tutti_midi_services::{
    Connection, ConnectionSettings, EndpointDeviceEvent, Error as Binding, Message, Operation,
    TimestampFrequency,
};
use tutti_rt_lock::Mutex;
use tutti_ump::tutti_units::Losses;

use super::client::Shared;
use super::clock::{pair, since_origin};
use super::error::map;
use crate::custom::{InputInterface, InputSink};
use crate::pairing::{Arrivals, Pairing};
use crate::{Arrival, Error, OsPortIdentity, Port};

/// The backend half of an input: the connection. Dropping it closes the connection; the handler
/// finishes the call it is in and is not called again. The client's close lets go of it too.
#[derive(Debug)]
pub(crate) struct Input {
    connection: Mutex<Option<Connection>>,
}

impl InputInterface for Input {
    /// Closes the connection, and returns how that went. What arrived before is still to be read.
    fn close(&self) -> Result<(), Error> {
        let connection = self.connection.lock().take();
        match connection {
            Some(connection) => connection
                .close()
                .map_err(|error| map(Operation::DisconnectEndpointConnection, error)),
            None => Ok(()),
        }
    }

    fn release(&self) {
        let connection = self.connection.lock().take();
        drop(connection);
    }
}

/// What the message handler owns: where it delivers, and how it pairs the service's clock with
/// the client's.
struct Delivery<P> {
    sink: InputSink,
    frequency: TimestampFrequency,
    arrivals: Arrivals,
    /// Reads the service's clock between two readings of the client's.
    pair: P,
}

impl<P: FnMut() -> Option<Pairing>> Delivery<P> {
    /// One message the service delivered, or why there is none: it is queued with the time it
    /// arrived, or counted lost. An input its application closed, or the client, takes nothing more.
    fn deliver(&mut self, message: Result<Message, Binding>) {
        if self.sink.is_closed() {
            return;
        }
        match message {
            Ok(message) => {
                let now = self.sink.now();
                let at = match since_origin(self.frequency, message.timestamp) {
                    Some(stamp) => self.arrivals.at(stamp, now, &mut self.pair),
                    None => self.arrivals.unstamped(now),
                };
                self.sink.push(Arrival::new(message.ump, at));
            }
            // A message that was delivered and could not be read is a message lost.
            Err(_) => self.sink.lose(Losses::lost(1)),
        }
        self.sink.notify();
    }
}

/// Opens a connection to the endpoint of `port`, which delivers to `sink`.
///
/// # Errors
///
/// [`Error::NotFound`] if the port is gone, and [`Error::Os`] for the call of the API that failed.
pub(super) fn open_input(shared: &Shared, port: &Port, sink: InputSink) -> Result<Input, Error> {
    let OsPortIdentity::MidiServices(id) = &port.identity else {
        return Err(Error::NotFound(port.id));
    };
    let started = shared.started()?;
    let (session, frequency) = (Arc::clone(&started.session), started.frequency);
    let mut delivery = Delivery {
        sink: sink.clone(),
        frequency,
        arrivals: Arrivals::default(),
        pair: {
            let sink = sink.clone();
            move || pair(|| sink.now(), &session, frequency)
        },
    };
    let device = {
        let handle = port.id;
        move |event: EndpointDeviceEvent| {
            // The device went away: the watcher reports it too, and the first report ends the input.
            if matches!(event, EndpointDeviceEvent::Disconnected) {
                sink.fail(Error::NotFound(handle));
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
            Binding::Refused { .. } => Error::NotFound(port.id),
            other => map(Operation::CreateEndpointConnection, other),
        })?;
    Ok(Input {
        connection: Mutex::new(Some(connection)),
    })
}

#[cfg(test)]
mod tests;
