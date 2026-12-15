use super::*;

const BOTH: &[Backend] = &[Backend::MidiServices, Backend::WinMm];

/// With no choice made a client opens the first of the services compiled in; with none compiled
/// in, the refusal says so.
#[test]
fn unspecified_is_the_first_available_else_unsupported() {
    assert_eq!(chosen(None, BOTH).unwrap(), Backend::MidiServices);
    assert_eq!(
        chosen(None, &[Backend::MidiServices]).unwrap(),
        Backend::MidiServices
    );
    assert_eq!(chosen(None, &[Backend::WinMm]).unwrap(), Backend::WinMm);
    assert!(matches!(chosen(None, &[]), Err(Error::Unsupported(_))));
}

/// A service that is named is used when it is compiled in, even where the other is the default; one
/// whose feature is off is refused by name, never replaced by the other.
#[test]
fn a_named_service_is_used_or_refused_by_name_and_never_replaced() {
    assert_eq!(chosen(Some(Backend::WinMm), BOTH).unwrap(), Backend::WinMm);
    assert_eq!(
        chosen(Some(Backend::MidiServices), BOTH).unwrap(),
        Backend::MidiServices
    );
    assert_eq!(
        chosen(Some(Backend::WinMm), &[Backend::WinMm]).unwrap(),
        Backend::WinMm
    );
    for (backend, available, named) in [
        (
            Backend::MidiServices,
            &[Backend::WinMm][..],
            "midi-services",
        ),
        (Backend::WinMm, &[Backend::MidiServices][..], "winmm"),
        (Backend::MidiServices, &[][..], "midi-services"),
        (Backend::WinMm, &[][..], "winmm"),
    ] {
        let Err(Error::Unsupported(reason)) = chosen(Some(backend), available) else {
            panic!("{backend:?} among {available:?}");
        };
        assert!(reason.contains(named), "{reason}");
    }
}

/// `open` refuses a named service whose feature is off, before anything is made, whatever else is
/// compiled in.
#[test]
fn open_refuses_a_backend_whose_feature_is_off_by_name() {
    if !cfg!(winmm_backend) {
        assert!(matches!(
            crate::Builder::new().backend(Backend::WinMm).open(),
            Err(Error::Unsupported(reason)) if reason.contains("winmm")
        ));
    }
    if !cfg!(services_backend) {
        assert!(matches!(
            crate::Builder::new().backend(Backend::MidiServices).open(),
            Err(Error::Unsupported(reason)) if reason.contains("midi-services")
        ));
    }
}
