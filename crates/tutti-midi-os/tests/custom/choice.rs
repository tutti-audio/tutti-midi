//! Choosing a backend, and reading back what a client was made on.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tutti_midi_os::custom::{Context, InputSink, OutputSink};
use tutti_midi_os::{Builder, Capabilities, Error, PortDirection, PortId};

use crate::loopback::{LoopInput, LoopOutput, Loopback, Minimal, Rig, port};

/// A client has one backend: a built-in one and a custom one together are refused, naming the
/// conflict, and the function is not run.
#[test]
fn a_built_in_backend_and_a_custom_one_together_are_refused() {
    let Some(&backend) = tutti_midi_os::Backend::available().first() else {
        // No built-in backend is compiled on this target: nothing to conflict with.
        return;
    };
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let result = Builder::new()
        .backend(backend)
        .custom({
            let ran = Arc::clone(&ran);
            move |_: Context| {
                ran.store(true, Ordering::SeqCst);
                Ok(Minimal)
            }
        })
        .open();
    match result {
        Err(Error::InvalidInput { setting, rule }) => {
            assert_eq!(setting, "backend");
            assert!(rule.contains("custom"), "{rule}");
        }
        other => panic!("expected the conflict, got {other:?}"),
    }
    assert!(!ran.load(Ordering::SeqCst));
}

/// A custom backend is no built-in one: `backend()` is `None`.
#[test]
fn a_custom_client_has_no_built_in_backend() {
    let rig = Rig::open(Vec::new());
    assert_eq!(rig.client.backend(), None);
}

/// A bad setting is refused before the function that makes the backend runs, and an error of the
/// function is `open`'s.
#[test]
fn the_function_runs_after_the_settings_are_checked_and_its_error_is_opens() {
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refused = Builder::new()
        .event_capacity(0)
        .custom({
            let ran = Arc::clone(&ran);
            move |_: Context| {
                ran.store(true, Ordering::SeqCst);
                Ok(Minimal)
            }
        })
        .open();
    assert!(matches!(
        refused,
        Err(Error::InvalidInput {
            setting: "event_capacity",
            ..
        })
    ));
    assert!(!ran.load(Ordering::SeqCst));
    let failed = Builder::new()
        .custom(|_: Context| -> Result<Minimal, Error> { Err(Error::PermissionDenied) })
        .open();
    assert!(matches!(failed, Err(Error::PermissionDenied)));
}

/// The settings a builder was given reach the backend through its `Context`.
#[test]
fn the_settings_reach_the_backend() {
    let rig = Rig::with(Vec::new(), |builder| {
        builder.name("loop name").event_capacity(7)
    });
    let settings = rig.loopback().context.settings();
    assert_eq!(settings.name, "loop name");
    assert_eq!(settings.event_capacity, 7);
}

/// `as_custom` gives the backend back as the type it was made as, on the client and on each handle,
/// and `None` as another type.
#[test]
fn as_custom_gives_the_backend_back_as_its_type() {
    let rig = Rig::open(vec![
        port(1, PortDirection::Input),
        port(2, PortDirection::Output),
    ]);
    assert!(rig.client.as_custom::<Loopback>().is_some());
    assert!(rig.client.as_custom::<Minimal>().is_none());
    let input = rig.client.open_input(PortId::from(1)).unwrap();
    assert!(input.as_custom::<LoopInput>().is_some());
    assert!(input.as_custom::<crate::loopback::MinimalInput>().is_none());
    let output = rig.client.open_output(PortId::from(2)).unwrap();
    assert!(output.as_custom::<LoopOutput>().is_some());
    assert!(
        output
            .as_custom::<crate::loopback::MinimalOutput>()
            .is_none()
    );
}

/// A backend reports its capabilities; one that does not has none.
#[test]
fn capabilities_are_the_backends_and_default_to_none() {
    let rig = Rig::open(Vec::new());
    let capabilities = rig.client.capabilities();
    assert!(capabilities.has_virtual_endpoint() && capabilities.has_sysex());
    assert!(!capabilities.has_midi2() && !capabilities.has_endpoint_info());
    let minimal = Builder::new()
        .custom(|_: Context| Ok(Minimal))
        .open()
        .unwrap();
    assert_eq!(minimal.capabilities(), Capabilities::default());
    assert_eq!(Capabilities::default(), Capabilities::new());
}

/// The sinks given to the backend are the types the traits name.
#[test]
fn the_sinks_are_send_and_sync() {
    fn assert_send_and_sync<T: Send + Sync>() {}
    assert_send_and_sync::<Context>();
    assert_send_and_sync::<InputSink>();
    assert_send_and_sync::<OutputSink>();
}
