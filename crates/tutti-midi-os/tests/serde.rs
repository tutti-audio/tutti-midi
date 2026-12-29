//! The persistent types write and read back: a port's identity and direction.
#![cfg(feature = "serde")]

use tutti_midi_os::{OsPortIdentity, PortDirection, WinMmPort};

fn round_trip<T>(value: &T) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    serde_json::from_str(&serde_json::to_string(value).expect("written")).expect("read back")
}

/// An identity of every kind is what it was, so a saved device is found again.
#[test]
fn an_identity_round_trips() {
    let named = WinMmPort::Named {
        name: "USB MIDI".to_owned(),
        manufacturer: 0x41,
        product: 0x12,
    };
    for identity in [
        OsPortIdentity::CoreMidi(-7),
        OsPortIdentity::alsa("Keystep", "Keystep MIDI 1"),
        OsPortIdentity::winmm_input(named.clone()),
        OsPortIdentity::winmm_output(WinMmPort::Interface("\\\\?\\usb#vid".to_owned())),
        OsPortIdentity::MidiServices("endpoint".to_owned()),
        OsPortIdentity::WebMidi("id".to_owned()),
        OsPortIdentity::Published("My Synth".to_owned()),
        OsPortIdentity::Other("outside".to_owned()),
    ] {
        assert_eq!(round_trip(&identity), identity);
    }
    assert_eq!(round_trip(&named), named);
}

/// The identity is written by its variant's name: renaming a variant breaks saved files.
#[test]
fn an_identity_is_written_by_the_name_of_its_variant() {
    let written = serde_json::to_string(&OsPortIdentity::CoreMidi(5)).unwrap();
    assert_eq!(written, r#"{"CoreMidi":5}"#);
}

#[test]
fn a_direction_round_trips() {
    for direction in [
        PortDirection::Input,
        PortDirection::Output,
        PortDirection::Bidirectional,
    ] {
        assert_eq!(round_trip(&direction), direction);
    }
}
