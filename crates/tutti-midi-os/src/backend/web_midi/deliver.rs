//! What one `midimessage` event does to its input.

use tutti_ump::Instant;
use tutti_ump::tutti_units::Losses;

use crate::Arrival;
use crate::custom::InputSink;
use crate::midi1::Reader;

/// Queues what `data`, the bytes of one event, holds, at the time `at` gives, or counts the event
/// lost when its bytes could not be read. Calls the notify function if either happened.
pub(super) fn deliver(
    sink: &InputSink,
    reader: &mut Reader,
    data: Option<&[u8]>,
    at: impl FnOnce() -> Instant,
) {
    let Some(bytes) = data else {
        sink.lose(Losses::lost(1));
        // A lost message can have been the end of a note.
        sink.notify();
        return;
    };
    let at = at();
    let mut queued = false;
    reader.push(bytes, |ump| {
        sink.push(Arrival::new(ump, at));
        queued = true;
    });
    // An event holds one message: nothing of it carries over to the next.
    reader.end_of_message();
    if queued {
        sink.notify();
    }
}

#[cfg(test)]
mod tests;
