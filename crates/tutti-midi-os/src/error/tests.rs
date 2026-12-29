use super::*;

fn os_error(code: Option<i32>) -> Error {
    Error::from_os_call("snd_seq_open", code, io::Error::other("cause"))
}

/// Every variant, built.
fn every_variant() -> Vec<Error> {
    vec![
        Error::invalid("event_capacity", "at least 1"),
        Error::Unsupported("no backend for this target"),
        Error::Unavailable(Unavailable::ServiceNotRunning),
        Error::PermissionDenied,
        Error::NotFound(PortId::from(3)),
        Error::WrongDirection {
            id: PortId::from(3),
            needed: PortDirection::Output,
        },
        Error::ResourceBusy,
        Error::NameInUse("My Synth".to_owned()),
        Error::NoDeviceIdentity,
        Error::NotReady,
        Error::WouldBlock { taken: 2 },
        Error::NotInProtocol {
            index: 1,
            protocol: Protocol::Midi1,
        },
        Error::NoByteStreamForm { index: 1 },
        Error::TooLong { index: 2 },
        Error::Closed,
        Error::timed_out("the scheduled packets to be delivered"),
        Error::Panicked,
        Error::Thread(Arc::new(io::Error::from_raw_os_error(11))),
        os_error(Some(-5)),
    ]
}

#[test]
fn the_error_and_its_kinds_are_send_and_sync() {
    fn assert_send_and_sync<T: Send + Sync + 'static>() {}
    assert_send_and_sync::<Error>();
    assert_send_and_sync::<Unavailable>();
}

#[test]
fn a_message_names_the_setting_the_port_the_call_and_the_count() {
    assert_eq!(
        Error::invalid("list_interval", "non-zero").to_string(),
        "list_interval: non-zero"
    );
    assert_eq!(
        Error::NotFound(PortId::from(9)).to_string(),
        "no port has id 9"
    );
    assert_eq!(
        Error::WrongDirection {
            id: PortId::from(9),
            needed: PortDirection::Input
        }
        .to_string(),
        "port 9 does not allow input"
    );
    assert_eq!(
        Error::WouldBlock { taken: 2 }.to_string(),
        "the destination is full after 2 packets"
    );
    assert_eq!(
        Error::NotInProtocol {
            index: 4,
            protocol: Protocol::Midi2
        }
        .to_string(),
        "packet 4 is of a message type MIDI 2.0 does not use"
    );
    assert_eq!(
        Error::TooLong { index: 3 }.to_string(),
        "the message at packet 3 is longer than one send takes"
    );
    assert_eq!(
        Error::NoByteStreamForm { index: 4 }.to_string(),
        "packet 4 has no bytes on a MIDI 1.0 byte stream"
    );
    assert_eq!(os_error(None).to_string(), "snd_seq_open failed");
    assert_eq!(Error::Closed.to_string(), "the client or handle is closed");
    assert_eq!(
        Error::timed_out("the queue").to_string(),
        "timed out waiting for the queue"
    );
    assert_eq!(
        Error::Unavailable(Unavailable::ApiMissing).to_string(),
        "the MIDI service is unavailable: the API is not installed"
    );
}

/// Every variant displays something.
#[test]
fn every_variant_has_a_message() {
    for error in every_variant() {
        assert!(!error.to_string().is_empty(), "{error:?}");
    }
}

/// A refused setting has no source: nothing of another type was refused.
#[test]
fn a_refused_setting_has_no_source() {
    assert!(
        Error::invalid("event_capacity", "at least 1")
            .source()
            .is_none()
    );
    assert!(
        Error::Unavailable(Unavailable::ApiMissing)
            .source()
            .is_none()
    );
}

/// The cause is the source, as its own type.
#[test]
fn a_call_and_a_thread_keep_their_cause_as_the_source() {
    let error = os_error(Some(-5));
    assert_eq!(error.source().unwrap().to_string(), "cause");
    let thread = Error::Thread(Arc::new(io::Error::from_raw_os_error(11)));
    assert_eq!(
        thread
            .source()
            .and_then(|s| s.downcast_ref::<io::Error>())
            .and_then(io::Error::raw_os_error),
        Some(11)
    );
    assert!(Error::Closed.source().is_none());
}

/// A clone keeps the source, so `error()` can answer again.
#[test]
fn a_clone_keeps_its_source() {
    let error = os_error(Some(-5));
    let again = error.clone();
    assert_eq!(again.source().unwrap().to_string(), "cause");
    assert_eq!(again.raw_os_error(), Some(-5));
}

#[test]
fn the_raw_code_is_the_calls_or_the_threads() {
    assert_eq!(os_error(Some(-304)).raw_os_error(), Some(-304));
    assert_eq!(os_error(None).raw_os_error(), None);
    assert_eq!(
        Error::Thread(Arc::new(io::Error::from_raw_os_error(11))).raw_os_error(),
        Some(11)
    );
    assert_eq!(Error::Closed.raw_os_error(), None);
}

/// The `std` kinds, and the error kept as the source.
#[test]
fn an_error_converts_into_the_io_error_kind_of_its_cause() {
    use io::ErrorKind as Kind;
    let kind = |error: Error| io::Error::from(error).kind();
    assert_eq!(kind(Error::invalid("a", "b")), Kind::InvalidInput);
    assert_eq!(kind(Error::Unsupported("x")), Kind::Unsupported);
    assert_eq!(
        kind(Error::Unavailable(Unavailable::WebMidiMissing)),
        Kind::Other
    );
    assert_eq!(kind(Error::PermissionDenied), Kind::PermissionDenied);
    assert_eq!(kind(Error::NotFound(PortId::from(1))), Kind::NotFound);
    assert_eq!(
        kind(Error::WrongDirection {
            id: PortId::from(1),
            needed: PortDirection::Input
        }),
        Kind::InvalidInput
    );
    assert_eq!(kind(Error::ResourceBusy), Kind::ResourceBusy);
    assert_eq!(
        kind(Error::NameInUse("My Synth".to_owned())),
        Kind::AlreadyExists
    );
    assert_eq!(kind(Error::NoDeviceIdentity), Kind::InvalidInput);
    assert_eq!(kind(Error::NotReady), Kind::NotConnected);
    assert_eq!(kind(Error::WouldBlock { taken: 0 }), Kind::WouldBlock);
    assert_eq!(
        kind(Error::NotInProtocol {
            index: 0,
            protocol: Protocol::Midi1
        }),
        Kind::InvalidInput
    );
    assert_eq!(
        kind(Error::NoByteStreamForm { index: 0 }),
        Kind::InvalidInput
    );
    assert_eq!(kind(Error::TooLong { index: 0 }), Kind::InvalidInput);
    assert_eq!(kind(Error::Closed), Kind::BrokenPipe);
    assert_eq!(kind(Error::timed_out("x")), Kind::TimedOut);
    assert_eq!(kind(Error::Panicked), Kind::Other);
    assert_eq!(
        kind(Error::Thread(Arc::new(io::Error::from(Kind::WouldBlock)))),
        Kind::WouldBlock
    );
    assert_eq!(kind(os_error(Some(1))), Kind::Other);

    let converted = io::Error::from(Error::WouldBlock { taken: 3 });
    let inner = converted.get_ref().and_then(|e| e.downcast_ref::<Error>());
    assert!(matches!(inner, Some(Error::WouldBlock { taken: 3 })));
}

/// `with_unsent` sets the packets of a timed out wait and leaves every other error as it is.
#[test]
fn with_unsent_sets_only_the_unsent_of_a_timed_out_wait() {
    let waited = Error::timed_out("the queue").with_unsent(Losses::lost(4));
    assert!(matches!(waited, Error::TimedOut { unsent, .. } if unsent == Losses::lost(4)));
    assert!(matches!(
        Error::Closed.with_unsent(Losses::lost(4)),
        Error::Closed
    ));
}

/// An error only the crate gives, returned by a backend, is named as the backend's mistake; any
/// other error is the backend's own and stays.
#[test]
fn an_error_only_the_crate_gives_is_a_backends_mistake() {
    for crate_only in [
        Error::NotReady,
        Error::NoDeviceIdentity,
        Error::NotInProtocol {
            index: 1,
            protocol: Protocol::Midi1,
        },
        Error::NoByteStreamForm { index: 1 },
        Error::WrongDirection {
            id: PortId::from(1),
            needed: PortDirection::Input,
        },
        Error::invalid("name", "no NUL"),
    ] {
        assert!(matches!(
            crate_only.into_backend_error(),
            Error::Os {
                call: "backend",
                ..
            }
        ));
    }
    assert!(matches!(
        Error::ResourceBusy.into_backend_error(),
        Error::ResourceBusy
    ));
    assert!(matches!(
        Error::WouldBlock { taken: 1 }.into_backend_error(),
        Error::WouldBlock { taken: 1 }
    ));
}

/// An `io::Error` of the system is an `Os` error with its code and itself as the source.
#[test]
fn an_io_error_is_an_os_error_with_its_code() {
    let error = Error::from_io("dup", io::Error::from_raw_os_error(9));
    assert_eq!(error.raw_os_error(), Some(9));
    assert!(matches!(&error, Error::Os { call: "dup", .. }));
    assert!(error.source().is_some());
    assert_eq!(
        Error::from_io("x", io::Error::other("no code")).raw_os_error(),
        None
    );
}
