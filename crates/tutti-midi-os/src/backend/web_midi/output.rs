//! An output: a `MIDIOutput` the bytes of each message are sent to.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::sync::mpsc::TrySendError;

use js_sys::Uint8Array;
use tutti_ump::byte_stream::Writer;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};
use wasm_bindgen::JsValue;
use web_sys::MidiOutput;

use super::access::{exception, performance_now};
use super::failure::{SendFailure, send_failure};
use super::time::{time, timestamp};
use crate::Error;
use crate::custom::{Context, OutputInterface, OutputSink};
use crate::pairing::{Departures, Pairing};

/// The backend half of an output.
///
/// The browser holds what `send_at` hands it until its time and says nothing of its delivery, so
/// there is nothing to wait for and nothing to take back: [`close`](OutputInterface::close) returns
/// at once and leaves the port open, because closing it would cancel what was sent for a later
/// time.
pub(crate) struct WebOutput {
    port: MidiOutput,
    /// Joins the SysEx7 packets of a message; the page has one thread, so a borrow is never
    /// contended.
    writer: RefCell<Writer>,
    /// The bytes of the message being sent, kept to be reused.
    scratch: RefCell<Vec<u8>>,
    departures: Cell<Departures>,
    context: Context,
    sink: OutputSink,
}

impl fmt::Debug for WebOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebOutput").finish_non_exhaustive()
    }
}

/// An output on `port`, which reports to `sink`.
pub(super) fn open_output(port: MidiOutput, context: &Context, sink: OutputSink) -> WebOutput {
    let writer = Writer::new(context.settings().sysex_capacity);
    WebOutput {
        port,
        writer: RefCell::new(writer),
        scratch: RefCell::new(Vec::new()),
        departures: Cell::default(),
        context: context.clone(),
        sink,
    }
}

impl WebOutput {
    /// Sends `packets`, each message as one `send`, stamped `time` (milliseconds on
    /// `performance.now()`) or, with none, now. A message the browser refuses and leaves the port
    /// open is counted lost; one that finds the port disconnected ends the call.
    fn transmit(&self, packets: &[Ump], time: Option<f64>) -> Result<(), SendFailure> {
        let mut writer = self.writer.borrow_mut();
        let mut bytes = self.scratch.borrow_mut();
        for (at, &ump) in packets.iter().enumerate() {
            let pushed = writer.push(ump);
            bytes.clear();
            bytes.extend(pushed.wire.bytes());
            let given_up = pushed.not_sent(false);
            if given_up != Losses::ZERO {
                self.sink.lose(given_up);
            }
            if bytes.is_empty() {
                continue;
            }
            let data = JsValue::from(Uint8Array::from(bytes.as_slice()));
            let sent = match time {
                Some(time) => self.port.send_with_timestamp(&data, time),
                None => self.port.send(&data),
            };
            if let Err(thrown) = sent {
                let (name, _) = exception(&thrown);
                match send_failure(&name) {
                    SendFailure::Closed => {
                        // This message and the rest of the call are not sent.
                        let lost = pushed.packets - 1 + packets.len() - at;
                        self.sink.lose(Losses::lost(lost as u64));
                        return Err(SendFailure::Closed);
                    }
                    SendFailure::Refused => {
                        self.sink.lose(Losses::lost(pushed.packets as u64));
                    }
                }
            }
        }
        Ok(())
    }

    /// Counts the packets of a System Exclusive message not whole yet, which are taken and never
    /// sent. The writer starts afresh, so each is counted once.
    fn give_up_unfinished(&self) {
        let capacity = self.context.settings().sysex_capacity;
        let unfinished = self.writer.replace(Writer::new(capacity)).open_packets();
        if unfinished > 0 {
            self.sink.lose(Losses::lost(unfinished as u64));
        }
    }

    /// The `DOMHighResTimeStamp` of the client's instant `at`. `None` where the page has no
    /// `performance`.
    fn departure_timestamp(&self, at: Instant) -> Option<f64> {
        let pairing = Pairing::try_measure(
            || self.context.now(),
            || performance_now().and_then(time).ok_or(()),
        )
        .ok()?;
        let mut departures = self.departures.get();
        let departure = departures.departure(at, pairing);
        self.departures.set(departures);
        Some(timestamp(departure))
    }
}

impl OutputInterface for WebOutput {
    /// Sends `packets` now. A port the browser says is no longer connected is
    /// [`Error::Closed`].
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.transmit(packets, None).map_err(|_| Error::Closed)
    }

    /// Hands `packets` to the browser for `at`. A page with no `performance` has no time to give,
    /// and the browser sends them now.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        self.transmit(packets, self.departure_timestamp(at))
            .map_err(|_| TrySendError::Disconnected(()))
    }

    /// The browser holds the packets, not this crate.
    fn scheduled(&self) -> usize {
        0
    }

    /// Returns at once: the browser reports no delivery to wait for. The port is not closed: a
    /// `MIDIPort.close` stops what was sent with a time still ahead (W3C Web MIDI API, 5.4,
    /// `close`), which this output's `close` is to let be delivered, and the API gives no way to
    /// wait for it. The first `send` opened the port; it stays open.
    fn close(&self) -> Result<(), Error> {
        self.give_up_unfinished();
        Ok(())
    }

    /// An output dropped unclosed gives up an unfinished message too.
    fn release(&self) {
        self.give_up_unfinished();
    }
}

#[cfg(test)]
mod tests {
    use tutti_ump::Ump;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::*;
    use crate::Builder;
    use crate::test_support::Fixture;

    /// The first packet of a System Exclusive message of more than one (M2-104 section 7.7).
    const START: [u32; 4] = [0x3016_7E01, 0x0203_0405, 0, 0];

    /// An output on a port that is never called: an unfinished message sends nothing.
    fn unfinished(
        fixture: &Fixture,
    ) -> (WebOutput, std::sync::Arc<crate::output_state::OutputState>) {
        let (sink, state) = fixture.output();
        let port = js_sys::Object::new().unchecked_into::<MidiOutput>();
        let output = open_output(port, &fixture.context, sink);
        output.send(&[Ump::masked(START)]).expect("a send");
        (output, state)
    }

    #[wasm_bindgen_test]
    fn close_counts_an_unfinished_message_once() {
        let fixture = Fixture::new(&Builder::new());
        let (output, state) = unfinished(&fixture);
        assert_eq!(state.unsent(), Losses::ZERO);
        output.close().expect("a close");
        assert_eq!(state.unsent(), Losses::lost(1));
        output.release();
        assert_eq!(state.unsent(), Losses::lost(1));
    }

    #[wasm_bindgen_test]
    fn release_counts_an_unfinished_message() {
        let fixture = Fixture::new(&Builder::new());
        let (output, state) = unfinished(&fixture);
        output.release();
        assert_eq!(state.unsent(), Losses::lost(1));
    }
}
