use super::*;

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
