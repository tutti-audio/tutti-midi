use std::error::Error as _;

use super::*;

/// A refusal by the user or by the page's policy is `Denied`, whichever of the two names the browser
/// uses.
#[test]
fn a_refusal_of_access_is_denied() {
    assert!(matches!(
        open_failure("NotAllowedError", "no"),
        Error::Denied
    ));
    assert!(matches!(
        open_failure("SecurityError", "not secure"),
        Error::Denied
    ));
}

/// A browser that cannot give Web MIDI is `Unavailable`.
#[test]
fn a_browser_with_no_web_midi_is_unavailable() {
    assert!(matches!(
        open_failure("NotSupportedError", ""),
        Error::Unavailable(Unavailable::WebMidiMissing)
    ));
}

/// Any other exception is an `Os` error that names the call and keeps the exception's name and message.
#[test]
fn another_exception_is_an_os_error_naming_the_call() {
    let error = open_failure("AbortError", "the page went away");
    assert!(matches!(
        &error,
        Error::Os {
            call: "requestMIDIAccess",
            ..
        }
    ));
    let cause = error
        .source()
        .expect("the exception is the cause")
        .to_string();
    assert_eq!(cause, "AbortError: the page went away");
}

/// A port that is gone ends the output; anything else is a refusal of the message.
#[test]
fn only_a_port_that_is_no_longer_connected_ends_the_output() {
    assert_eq!(send_failure("InvalidStateError"), SendFailure::Closed);
    for name in ["TypeError", "NotAllowedError", "InvalidAccessError", ""] {
        assert_eq!(send_failure(name), SendFailure::Refused, "{name}");
    }
}
