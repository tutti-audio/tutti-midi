//! An input: a Core MIDI input port connected to one source, whose callback fills the input's queue.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tutti_core_midi::{HostTime, Input, Message, Timebase, find_source};
use tutti_rt_lock::Mutex;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use super::client::os_error;
use super::listing::unique_id;
use crate::custom::{Context, InputInterface, InputSink};
use crate::pairing::{Arrivals, Pairing};
use crate::{Arrival, Error, OsPortIdentity, Port};

/// What the input and the thread that reports its losses share: the port, which a close or a release
/// takes, and what was reported of its losses.
#[derive(Debug)]
pub(super) struct ConnectedInput {
    port: Mutex<Option<Input>>,
    sink: InputSink,
    /// The losses of the port reported to the sink so far.
    reported: AtomicU64,
}

impl ConnectedInput {
    /// Reports to the sink what the port lost since the last report (a packet that ended inside a
    /// message), and the panic of its callback, if there was one.
    pub(super) fn report(&self) {
        let (lost, panicked) = match self.port.lock().as_ref() {
            Some(port) => (port.losses().lost, port.panicked()),
            None => return,
        };
        let before = self.reported.swap(lost, Ordering::AcqRel);
        if lost > before {
            self.sink.lose(Losses::lost(lost - before));
        }
        if panicked {
            self.sink.fail(Error::Panicked);
        }
    }

    /// Disconnects the port, which waits for a call of its callback in progress, and reports what it
    /// lost. Does nothing the second time.
    fn disconnect(&self) {
        self.report();
        let port = self.port.lock().take();
        drop(port);
    }
}

/// The backend half of an input.
#[derive(Debug)]
pub(super) struct CoreMidiInput(Arc<ConnectedInput>);

impl InputInterface for CoreMidiInput {
    /// Disconnects the port, and waits for a call of its callback in progress. What arrived before
    /// is still to be read.
    fn close(&self) -> Result<(), Error> {
        self.0.disconnect();
        Ok(())
    }

    fn release(&self) {
        self.0.disconnect();
    }
}

/// The protocol a port is received in: the one it is in, and MIDI 2.0, which converts nothing, where
/// none is agreed.
pub(super) fn protocol_of(port: &Port) -> Protocol {
    port.protocol.unwrap_or(Protocol::Midi2)
}

/// The pairing of the host clock with the client's, read once for a delivered list.
pub(super) fn pairing(sink: &InputSink, timebase: Timebase) -> Pairing {
    let before = sink.now();
    let os = timebase.duration(HostTime::now());
    Pairing::midpoint(before, sink.now(), os)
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
) -> Result<(CoreMidiInput, Arc<ConnectedInput>), Error> {
    let OsPortIdentity::CoreMidi(raw) = port.identity else {
        return Err(Error::NotFound(port.id));
    };
    let unique = unique_id(port.id).ok_or(Error::NotFound(port.id))?;
    let source = find_source(unique).map_err(|error| not_found_or_os(error, port))?;
    debug_assert_eq!(source.id().get(), raw);
    let timebase = Timebase::get().map_err(os_error)?;
    let mut arrivals = Arrivals::default();
    let delivery = sink.clone();
    let name = format!("{} in", context.settings().name);
    let input = Input::connect(
        client,
        &name,
        protocol_of(port),
        &source,
        {
            let sink = sink.clone();
            move || pairing(&sink, timebase)
        },
        move |pairing: &mut Pairing, message: Message| {
            arrive(&delivery, &mut arrivals, timebase, pairing, message);
        },
    )
    .map_err(|error| not_found_or_os(error, port))?;
    let receiving = Arc::new(ConnectedInput {
        port: Mutex::new(Some(input)),
        sink,
        reported: AtomicU64::new(0),
    });
    Ok((CoreMidiInput(Arc::clone(&receiving)), receiving))
}

/// The error of an open: a source that is not there (any more) is `NotFound`.
pub(super) fn not_found_or_os(error: tutti_core_midi::Error, port: &Port) -> Error {
    use tutti_core_midi::Error as Binding;
    match error {
        Binding::WrongObjectType(_) | Binding::ObjectChanged { .. } => Error::NotFound(port.id),
        Binding::Os { code, .. } if code == OBJECT_NOT_FOUND => Error::NotFound(port.id),
        other => os_error(other),
    }
}

/// `kMIDIObjectNotFound` (`MIDIServices.h`): no object has the id.
const OBJECT_NOT_FOUND: i32 = -10842;

/// Delivers `message` to `sink`: stamped by `pairing` of the host clock with the client's, or now if
/// the system did not stamp it (a list sent with no time is stamped 0, which `MIDISendEventList`
/// reads as now), in the order it arrived.
pub(super) fn arrive(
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
    let at = if message.timestamp.get() == 0 {
        arrivals.unstamped(now)
    } else {
        arrivals.at(timebase.duration(message.timestamp), now, || Some(*pairing))
    };
    sink.push(Arrival::new(message.ump, at));
    sink.notify();
}
