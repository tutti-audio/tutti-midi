use super::*;

/// What a target compiles: as many services as it has backends built, each once.
#[test]
fn the_available_services_are_the_ones_this_build_compiled() {
    let built = [
        cfg!(all(target_os = "linux", alsa_backend)),
        cfg!(target_os = "macos"),
        cfg!(web_backend),
        cfg!(services_backend),
        cfg!(winmm_backend),
    ];
    assert_eq!(
        Backend::available().len(),
        built.iter().filter(|built| **built).count()
    );
    for (at, backend) in Backend::available().iter().enumerate() {
        assert!(
            !Backend::available()[..at].contains(backend),
            "{backend:?} twice"
        );
    }
}

/// On Linux the one service is ALSA's, listed when alsa-lib was new enough.
#[cfg(target_os = "linux")]
#[test]
fn linux_lists_alsa_when_it_was_built() {
    assert_eq!(
        Backend::available().contains(&Backend::Alsa),
        cfg!(alsa_backend)
    );
}

/// On macOS the one service is Core MIDI.
#[cfg(target_os = "macos")]
#[test]
fn macos_lists_core_midi() {
    assert_eq!(Backend::available(), [Backend::CoreMidi]);
}

/// On a target with no backend the list is empty, and a build of that target opens nothing, naming
/// why.
#[cfg(not(any(
    all(target_os = "linux", alsa_backend),
    target_os = "macos",
    web_backend,
    windows
)))]
#[test]
fn a_target_with_no_service_lists_none() {
    assert!(Backend::available().is_empty());
    assert!(matches!(
        Builder::new().open(),
        Err(crate::Error::Unsupported(_))
    ));
}

/// On Windows a feature that is off takes its service out of the list: the default is the first
/// that is left, and none is left with neither.
#[cfg(windows)]
#[test]
fn a_windows_feature_that_is_off_is_not_listed() {
    assert_eq!(
        Backend::available().contains(&Backend::MidiServices),
        cfg!(services_backend)
    );
    assert_eq!(
        Backend::available().contains(&Backend::WinMm),
        cfg!(winmm_backend)
    );
    if cfg!(services_backend) {
        assert_eq!(Backend::available().first(), Some(&Backend::MidiServices));
    }
}

/// Choosing a service sets it, and a client that chose one this build did not compile is refused by
/// name, whatever else is compiled.
#[cfg(target_os = "linux")]
#[test]
fn choosing_a_service_that_is_not_compiled_is_refused_by_name() {
    let opened = Builder::new().backend(Backend::Alsa).open();
    if Backend::available().contains(&Backend::Alsa) {
        drop(opened);
    } else {
        assert!(
            matches!(opened, Err(crate::Error::Unsupported(reason)) if reason.contains("ALSA")
            || reason.contains("alsa"))
        );
    }
}

/// A client reports the backend it uses: the one chosen, and with none chosen the first available.
#[cfg(all(target_os = "linux", alsa_backend))]
#[test]
fn a_client_reports_its_backend() {
    assert_eq!(
        Builder::new().open().unwrap().backend(),
        Some(Backend::Alsa)
    );
    assert_eq!(
        Builder::new()
            .backend(Backend::Alsa)
            .open()
            .unwrap()
            .backend(),
        Some(Backend::Alsa)
    );
    assert_eq!(Backend::available().first(), Some(&Backend::Alsa));
}

/// The choice between the two Windows backends.
#[cfg(windows)]
mod windows {
    use super::*;
    use crate::Error;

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
}

/// Each service prints as its maker writes it.
#[test]
fn a_service_prints_its_name() {
    #[cfg(target_os = "linux")]
    assert_eq!(Backend::Alsa.to_string(), "ALSA");
    #[cfg(target_os = "macos")]
    assert_eq!(Backend::CoreMidi.to_string(), "Core MIDI");
    #[cfg(windows)]
    {
        assert_eq!(Backend::MidiServices.to_string(), "Windows MIDI Services");
        assert_eq!(Backend::WinMm.to_string(), "WinMM");
    }
    #[cfg(web_backend)]
    assert_eq!(Backend::WebMidi.to_string(), "Web MIDI");
}
