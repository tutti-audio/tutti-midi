use super::*;

/// The API missing and the service stopped are the service not being there, whatever call found
/// it; any other failure is the call that failed, with its code and the binding's error.
#[test]
fn a_service_that_is_not_there_is_unavailable_and_another_failure_is_the_call() {
    assert!(matches!(
        os_error(Operation::Start, Binding::ApiMissing { code: -2147221164 }),
        Error::Unavailable(Unavailable::ApiMissing)
    ));
    assert!(matches!(
        os_error(Operation::Start, Binding::ServiceUnavailable),
        Error::Unavailable(Unavailable::ServiceNotRunning)
    ));
    let error = os_error(Operation::MidiSessionCreate, Binding::Closed);
    let Error::Os { call, code, source } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(*call, "MidiSession.Create");
    assert_eq!(*code, None, "the binding found this one itself");
    assert_eq!(source.to_string(), Binding::Closed.to_string());
}

/// A failure that names its own member keeps it, whatever call was being made; one that does not
/// takes the call's.
#[test]
fn the_member_the_binding_names_wins() {
    let failed = Binding::Os {
        operation: Operation::FindAll,
        code: -1,
    };
    let Error::Os { call, code, .. } = os_error(Operation::Start, failed) else {
        panic!("an Os error");
    };
    assert_eq!(
        (call, code),
        ("MidiEndpointDeviceInformation.FindAll", Some(-1))
    );
    let Error::Os { call, .. } = os_error(Operation::Start, Binding::BufferFull) else {
        panic!("an Os error");
    };
    assert_eq!(call, Operation::Start.name());
}
