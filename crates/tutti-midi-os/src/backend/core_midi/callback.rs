//! What a receive callback of Core MIDI tells its sink beside the messages: a loss, and its own
//! panic.

use tutti_ump::tutti_units::Losses;

use crate::Error;
use crate::custom::InputSink;

/// Counts `losses` in `sink` and calls the notify function.
pub(super) fn lose(sink: &InputSink, losses: Losses) {
    sink.lose(losses);
    // A lost packet can have been the end of a note.
    sink.notify();
}

/// Runs `call`, the body of a callback. A panic out of it ends the input of `sink` with
/// [`Error::Panicked`] as it unwinds: the binding contains the panic and does not call the
/// callback again, so the input would otherwise go silent with nothing to say so.
pub(super) fn fail_on_panic<R>(sink: &InputSink, call: impl FnOnce() -> R) -> R {
    struct FailOnPanic<'a>(&'a InputSink);

    impl Drop for FailOnPanic<'_> {
        fn drop(&mut self) {
            if std::thread::panicking() {
                self.0.fail(Error::Panicked);
            }
        }
    }

    let _guard = FailOnPanic(sink);
    call()
}

#[cfg(test)]
mod tests;
