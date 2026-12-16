//! An output: a `MIDIOutput` the bytes of each message are sent to.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::sync::mpsc::TrySendError;

use js_sys::Uint8Array;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};
use wasm_bindgen::JsValue;
use web_sys::MidiOutput;

use super::access::{exception, performance_now};
use super::failure::{SendFailure, send_failure};
use super::time::{reading, timestamp};
use super::wire::append;
use crate::Error;
use crate::custom::{Context, OutputInterface, OutputSink};
use crate::midi1::Writer;
use crate::pairing::Pairing;

/// The backend half of an output.
///
/// The browser holds what `send_at` hands it until its time and says nothing of its delivery, so
/// there is nothing to wait for and nothing to take back: [`close`](OutputInterface::close) returns at
/// once and leaves the port open, because closing it would cancel what was sent for a later time.
pub(crate) struct WebOutput {
    port: MidiOutput,
    /// Joins the SysEx7 packets of a message; the page has one thread, so a borrow is never contended.
    writer: RefCell<Writer>,
    /// The bytes of the message being sent, kept to be reused.
    scratch: RefCell<Vec<u8>>,
    /// The messages the writer dropped that were counted lost.
    reported: Cell<u64>,
    context: Context,
    sink: OutputSink,
}

impl fmt::Debug for WebOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebOutput").finish_non_exhaustive()
    }
}

/// Opens an output on `port`, which reports to `sink`.
///
/// # Errors
///
/// [`Error::InvalidInput`] if `sysex_capacity` is one the joiner of SysEx7 packets cannot hold.
pub(super) fn open_output(
    port: MidiOutput,
    context: &Context,
    sink: OutputSink,
) -> Result<WebOutput, Error> {
    let writer = Writer::new(context.settings().sysex_capacity).map_err(|_| {
        Error::invalid(
            "sysex_capacity",
            "a capacity the joiner of SysEx7 packets can hold",
        )
    })?;
    Ok(WebOutput {
        port,
        writer: RefCell::new(writer),
        scratch: RefCell::new(Vec::new()),
        reported: Cell::new(0),
        context: context.clone(),
        sink,
    })
}

impl WebOutput {
    /// Sends `packets`, each message as one `send`, stamped `time` (milliseconds on
    /// `performance.now()`) or, with none, now. A message the browser refuses and leaves the port
    /// open is counted lost; one that finds the port disconnected ends the call.
    fn transmit(&self, packets: &[Ump], time: Option<f64>) -> Result<(), SendFailure> {
        let mut writer = self.writer.borrow_mut();
        let mut bytes = self.scratch.borrow_mut();
        for (at, &ump) in packets.iter().enumerate() {
            bytes.clear();
            let wrote = append(writer.push(ump), &mut bytes);
            let dropped = writer.dropped().lost;
            if dropped > self.reported.get() {
                // A message past `sysex_capacity` was taken and is not sent.
                self.sink.lose(Losses::lost(dropped - self.reported.get()));
                self.reported.set(dropped);
            }
            if !wrote {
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
                        // This packet and the rest of the call are not sent.
                        self.sink.lose(Losses::lost((packets.len() - at) as u64));
                        return Err(SendFailure::Closed);
                    }
                    SendFailure::Refused => self.sink.lose(Losses::lost(1)),
                }
            }
        }
        Ok(())
    }

    /// The `DOMHighResTimeStamp` of the client's instant `at`, by a pairing of the two clocks read now.
    fn time_of(&self, at: Instant) -> Option<f64> {
        let before = self.context.now();
        let os = reading(performance_now()?);
        let pairing = Pairing::midpoint(before, self.context.now(), os);
        Some(timestamp(pairing.departure(at)))
    }
}

impl OutputInterface for WebOutput {
    /// Sends `packets` now. A port the browser says is no longer connected is
    /// [`Error::Closed`].
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.transmit(packets, None).map_err(|_| Error::Closed)
    }

    /// Hands `packets` to the browser for `at`. A page with no `performance` has no time to give, and
    /// the browser sends them now.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        self.transmit(packets, self.time_of(at))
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
        Ok(())
    }
}
