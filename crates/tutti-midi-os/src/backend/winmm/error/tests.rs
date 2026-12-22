use super::*;

fn os_code(operation: Operation, code: i32) -> Binding {
    Binding::Os { operation, code }
}

/// Opening a port another application holds is `ResourceBusy`; a port that is not there, or moved,
/// is `NotFound` of the handle; anything else is the call that failed, with its code.
#[test]
fn an_open_that_fails_is_busy_gone_or_the_call() {
    let handle = PortId::from(9);
    assert!(matches!(
        open_error(os_code(Operation::MidiInOpen, 4), handle),
        Error::ResourceBusy
    ));
    assert!(matches!(
        open_error(os_code(Operation::MidiOutOpen, 2), handle),
        Error::NotFound(found) if found == handle
    ));
    assert!(matches!(
        open_error(Binding::PortMoved { operation: Operation::MidiInOpen }, handle),
        Error::NotFound(found) if found == handle
    ));
    let error = open_error(os_code(Operation::MidiInOpen, 7), handle);
    let Error::Os { call, code, .. } = &error else {
        panic!("{error:?}");
    };
    assert_eq!((*call, *code), ("midiInOpen", Some(7)));
}

/// A close that waited and found no answer is a timeout that names what it waited for.
#[test]
fn a_close_that_waits_names_what_it_waited_for() {
    assert!(matches!(
        close_input_error(Binding::CloseNotConfirmed),
        Error::TimedOut {
            waiting_for: "the driver to confirm the close",
            ..
        }
    ));
    assert!(matches!(
        close_input_error(Binding::HandlerBusy),
        Error::TimedOut { .. }
    ));
    assert!(matches!(
        close_input_error(Binding::WorkerBusy),
        Error::TimedOut { .. }
    ));
    assert!(matches!(
        close_input_error(Binding::CloseInHandler),
        Error::Os { .. }
    ));
}

/// A thread the operating system refused is the crate's own thread error, with the cause.
#[test]
fn a_thread_refused_is_a_thread_error() {
    let refused = std::io::Error::from_raw_os_error(8);
    assert!(matches!(
        os_error(Binding::Thread(refused)),
        Error::Thread(source) if source.raw_os_error() == Some(8)
    ));
}
