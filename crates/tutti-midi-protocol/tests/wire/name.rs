//! The display cut of a name and the random Product Instance Id (M2-104 §7.1.4, §7.1.5, §1.8).

use tutti_midi_protocol::{name_truncated, random_instance_id};
use tutti_ump::stream::BlockName;

// §7.1.5: the Id is ASCII 32-126 and at most 42 bytes; the 128 random bits are
// 32 lowercase hex digits, leading zeros kept.
#[test]
fn a_random_product_instance_id_is_32_lowercase_hex_digits() {
    assert_eq!(random_instance_id([0; 16]).as_str(), "0".repeat(32));
    assert_eq!(random_instance_id([0xAB; 16]).as_str(), "ab".repeat(16));
    let mixed = [
        0x00, 0x01, 0x0F, 0x10, 0x7E, 0x7F, 0x80, 0xFF, 0xDE, 0xAD, 0xBE, 0xEF, 0x09, 0xA0, 0x00,
        0x5C,
    ];
    assert_eq!(
        random_instance_id(mixed).as_str(),
        "00010f107e7f80ffdeadbeef09a0005c"
    );
}

fn truncated(text: &str) -> Option<BlockName> {
    name_truncated(text)
}

/// `name_truncated` keeps a name that fits whole and cuts a longer one at the last
/// character boundary within the bound, so the cut text is valid UTF-8 and never
/// longer than the type holds: a two-byte character that would straddle byte 91
/// is dropped whole.
#[test]
fn a_truncated_name_is_cut_at_a_character_boundary() {
    assert_eq!(truncated("Keys").unwrap().as_str(), "Keys");
    let fits = "a".repeat(91);
    assert_eq!(truncated(&fits).unwrap().as_str(), fits);
    assert_eq!(truncated(&"a".repeat(200)).unwrap().as_str(), fits);
    // 90 bytes, then an e-acute of two bytes across the bound.
    let straddling = format!("{}é", "a".repeat(90));
    assert_eq!(straddling.len(), 92);
    assert_eq!(truncated(&straddling).unwrap().as_str(), "a".repeat(90));
    // 89 bytes, then the same character fits exactly.
    let fitting = format!("{}é", "a".repeat(89));
    assert_eq!(truncated(&fitting).unwrap().as_str(), fitting);
}

/// What no name can hold is refused by `name_truncated` as by `Name::new`: a NUL and a
/// Byte Order Mark. Only the length is cut.
#[test]
fn a_truncated_name_still_refuses_a_nul_and_a_bom() {
    assert_eq!(truncated("a\0b"), None);
    assert_eq!(truncated("\u{FEFF}a"), None);
    let long_with_nul = format!("{}\0", "a".repeat(200));
    assert_eq!(truncated(&long_with_nul), None);
}

/// M2-104 §1.8: a name is held in NFC, so the display cut composes before it cuts: 49 "e" with
/// a combining accent are 147 bytes as sent and 98 composed, and a fiftieth is cut away whole.
#[test]
fn a_truncated_name_is_composed_before_it_is_cut() {
    let composed = truncated(&"e\u{301}".repeat(60)).unwrap();
    assert_eq!(composed.as_str(), "\u{e9}".repeat(45));
    assert_eq!(truncated("Cafe\u{301}").unwrap().as_str(), "Caf\u{e9}");
}
