use super::*;

/// A bare name is shared by identical units; everything else names one.
#[test]
fn only_a_bare_name_is_shared_by_units() {
    let named = WinMmPort::Named {
        name: "USB MIDI".into(),
        manufacturer: 1,
        product: 2,
    };
    let path = WinMmPort::Interface("\\\\?\\usb#vid".into());
    assert!(!OsPortIdentity::alsa("a", "b").names_a_unit());
    assert!(!OsPortIdentity::winmm_input(named.clone()).names_a_unit());
    assert!(!OsPortIdentity::winmm_output(named).names_a_unit());
    assert!(OsPortIdentity::winmm_input(path.clone()).names_a_unit());
    assert!(OsPortIdentity::winmm_output(path).names_a_unit());
    assert!(OsPortIdentity::CoreMidi(7).names_a_unit());
    assert!(OsPortIdentity::MidiServices("id".into()).names_a_unit());
    assert!(OsPortIdentity::WebMidi("id".into()).names_a_unit());
    assert!(OsPortIdentity::Other("id".into()).names_a_unit());
}

/// A WinMM input and an output of one device are two identities.
#[test]
fn the_direction_is_part_of_a_winmm_identity() {
    let port = WinMmPort::Interface("path".into());
    assert_ne!(
        OsPortIdentity::winmm_input(port.clone()),
        OsPortIdentity::winmm_output(port)
    );
}

#[test]
fn identities_display_by_their_kind() {
    let named = WinMmPort::Named {
        name: "Synth".into(),
        manufacturer: 0x41,
        product: 0x0A,
    };
    assert_eq!(
        OsPortIdentity::alsa("Keys", "Port 1").to_string(),
        "alsa:Keys/Port 1"
    );
    assert_eq!(OsPortIdentity::CoreMidi(-5).to_string(), "coremidi:-5");
    assert_eq!(
        OsPortIdentity::winmm_output(named).to_string(),
        "winmm-out:Synth/0041:000a"
    );
    assert_eq!(
        OsPortIdentity::WebMidi("x".into()).to_string(),
        "web-midi:x"
    );
    assert_eq!(OsPortIdentity::Other("x".into()).to_string(), "other:x");
}
