//! What a `DOMException` the browser gives is, as this crate's errors.

use std::io;

use crate::{Error, Unavailable};

/// The error of a `requestMIDIAccess` that rejected with a `DOMException` named `name`, whose message
/// is `message`.
pub(super) fn open_failure(name: &str, message: &str) -> Error {
    match name {
        "NotAllowedError" | "SecurityError" => Error::Denied,
        "NotSupportedError" => Error::Unavailable(Unavailable::WebMidiMissing),
        _ => Error::os(
            "requestMIDIAccess",
            None,
            io::Error::other(format!("{name}: {message}")),
        ),
    }
}

/// What a refused `MIDIOutput.send` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SendFailure {
    /// The port is no longer connected (`InvalidStateError`): the output ends.
    Closed,
    /// The browser refused this message and the port stays: a System Exclusive message on an access
    /// opened without it (`NotAllowedError`, which older browsers throw as `InvalidAccessError`), or bytes it does not take
    /// (`TypeError`).
    Refused,
}

/// The kind of a `send` that threw a `DOMException` or an error named `name`.
pub(super) fn send_failure(name: &str) -> SendFailure {
    match name {
        "InvalidStateError" => SendFailure::Closed,
        _ => SendFailure::Refused,
    }
}

#[cfg(test)]
mod tests;
