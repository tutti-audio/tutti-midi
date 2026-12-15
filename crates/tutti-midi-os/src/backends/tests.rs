use super::*;

/// What a target compiles: as many services as it has backends built, each once.
#[test]
fn the_available_services_are_the_ones_this_build_compiled() {
    let built = [
        cfg!(all(target_os = "linux", alsa_backend)),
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

/// On a target with no backend the list is empty, and a build of that target opens nothing, naming
/// why.
#[cfg(not(any(all(target_os = "linux", alsa_backend), windows)))]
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
    assert_eq!(Builder::new().open().unwrap().backend(), Backend::Alsa);
    assert_eq!(
        Builder::new()
            .backend(Backend::Alsa)
            .open()
            .unwrap()
            .backend(),
        Backend::Alsa
    );
    assert_eq!(Backend::available().first(), Some(&Backend::Alsa));
}
