//! A product's version text as a Software Revision Level (M2-104 §7.1.3).

use tutti_midi_protocol::{SoftwareRevisionDisplay, parse_software_revision};
use tutti_ump::U7;

/// A software revision's text reads back as the same revision.
#[test]
fn a_software_revision_shows_what_it_parses_from() {
    for (text, shown) in [
        ("1.2.3", "1.2.3"),
        ("1.2", "1.2.0"),
        ("0.0.1.9", "0.0.1.9"),
        ("127.127.127.127", "127.127.127.127"),
    ] {
        let revision = parse_software_revision(text).unwrap();
        let displayed = SoftwareRevisionDisplay::new(revision).to_string();
        assert_eq!(displayed, shown);
        assert_eq!(parse_software_revision(&displayed), Ok(revision));
    }
}

/// The Software Revision Level is "typically the version of software or
/// firmware" (§7.1.3, Figure 14, word 4: four 7-bit bytes), so a product's
/// version text `1.2.3` is the bytes 01 02 03 00, and a part that no 7-bit byte
/// holds is no revision.
/// Spec: m2-104/7.1.3#2
#[test]
fn a_revision_is_set_from_the_products_version() {
    for (version, bytes) in [
        ("1.2.3", [1, 2, 3, 0]),
        ("0.1.0-alpha.2", [0, 1, 0, 0]),
        ("127.127", [127, 127, 0, 0]),
        ("1.2.3.4", [1, 2, 3, 4]),
    ] {
        let revision = parse_software_revision(version).unwrap();
        assert_eq!(
            revision.get(),
            bytes.map(|byte| U7::new(byte).unwrap()),
            "{version}"
        );
    }
    for refused in ["", "1", "1.128", "a.b", "1.2.3.4.5", "1..2", "-1.0"] {
        assert!(parse_software_revision(refused).is_err(), "{refused:?}");
    }
}
