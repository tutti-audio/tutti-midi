//! An input: a Core MIDI input port connected to one source, whose callback fills the input's
//! queue.

use tutti_core_midi::{Event, HostTime, Input, Message, Timebase, find_source};
use tutti_rt_lock::Mutex;

use super::callback::{fail_on_panic, lose};
use super::client::os_error;
use super::listing::unique_id;
use crate::custom::{Context, InputInterface, InputSink};
use crate::pairing::{Arrivals, Pairing};
use crate::port::protocol_to_ask;
use crate::{Arrival, Error, OsPortIdentity, Port};

/// The backend half of an input: the port, which a close or a release takes.
#[derive(Debug)]
pub(super) struct CoreMidiInput(Mutex<Option<Input>>);

impl CoreMidiInput {
    /// Disconnects the port, which waits for a call of its callback in progress. Does nothing the
    /// second time.
    fn disconnect(&self) {
        let port = self.0.lock().take();
        drop(port);
    }
}

impl InputInterface for CoreMidiInput {
    /// Disconnects the port, and waits for a call of its callback in progress. What arrived before
    /// is still to be read.
    fn close(&self) -> Result<(), Error> {
        self.disconnect();
        Ok(())
    }

    fn release(&self) {
        self.disconnect();
    }
}

/// The pairing of the host clock with the client's, read once for a delivered list.
pub(super) fn pairing(sink: &InputSink, timebase: Timebase) -> Pairing {
    Pairing::measure(|| sink.now(), || timebase.to_duration(HostTime::now()))
}

/// Opens an input on the source of `port`, which delivers to `sink`.
///
/// # Errors
///
/// [`Error::NotFound`] if the source is gone or is another's now, and [`Error::Os`] for the call of
/// Core MIDI that failed.
pub(super) fn open_input(
    client: tutti_core_midi::Client,
    context: &Context,
    port: &Port,
    sink: InputSink,
) -> Result<CoreMidiInput, Error> {
    let OsPortIdentity::CoreMidi(raw) = port.identity else {
        return Err(Error::NotFound(port.id));
    };
    let unique = unique_id(port.id).ok_or(Error::NotFound(port.id))?;
    let source = find_source(unique).map_err(|error| not_found_or_os(error, port))?;
    debug_assert_eq!(source.id().get(), raw);
    let timebase = Timebase::current().map_err(os_error)?;
    let mut arrivals = Arrivals::default();
    let delivery = sink.clone();
    let name = format!("{} in", context.settings().name);
    let input = Input::connect(
        client,
        &name,
        protocol_to_ask(port.protocol),
        &source,
        move || fail_on_panic(&sink, || pairing(&sink, timebase)),
        move |pairing: &mut Pairing, event: Event| {
            fail_on_panic(&delivery, || {
                receive(&delivery, &mut arrivals, timebase, pairing, event);
            });
        },
    )
    .map_err(|error| not_found_or_os(error, port))?;
    Ok(CoreMidiInput(Mutex::new(Some(input))))
}

/// The error of an open: a source that is not there (any more) is `NotFound`.
pub(super) fn not_found_or_os(error: tutti_core_midi::Error, port: &Port) -> Error {
    use tutti_core_midi::Error as Binding;
    match error {
        Binding::WrongObjectType(_) | Binding::ObjectChanged { .. } => Error::NotFound(port.id),
        error if error.is_object_not_found() => Error::NotFound(port.id),
        other => os_error(other),
    }
}

/// Delivers `event` of the binding to `sink`: a message as an arrival, and a loss counted where
/// the binding found it.
pub(super) fn receive(
    sink: &InputSink,
    arrivals: &mut Arrivals,
    timebase: Timebase,
    pairing: &Pairing,
    event: Event,
) {
    match event {
        Event::Message(message) => arrive(sink, arrivals, timebase, pairing, message),
        Event::Lost(losses) => lose(sink, losses),
        // A kind the binding names after this was written is not music.
        _ => {}
    }
}

/// Delivers `message` to `sink`: stamped by `pairing` of the host clock with the client's, or now
/// if the system did not stamp it (a list sent with no time is stamped 0, which `MIDISendEventList`
/// reads as now), in the order it arrived.
fn arrive(
    sink: &InputSink,
    arrivals: &mut Arrivals,
    timebase: Timebase,
    pairing: &Pairing,
    message: Message,
) {
    if sink.is_closed() {
        return;
    }
    let now = sink.now();
    // A list sent with no time is stamped 0.
    let stamp = (message.timestamp.get() != 0).then(|| timebase.to_duration(message.timestamp));
    let at = arrivals.arrival(stamp, now, || Some(*pairing));
    sink.push(Arrival::new(message.ump, at));
    sink.notify();
}
