use super::*;

/// A minted handle is never given to another key, not even after the first key is gone.
#[test]
fn minted_ids_are_never_reused() {
    let mut minter = PortIds::new();
    let first = minter.id_for("a");
    let second = minter.id_for("b");
    assert_ne!(first, second);
    assert_eq!(minter.id_for("a"), first, "a key keeps its handle");
    let third = minter.id_for("c");
    assert!(third != first && third != second);
}

/// A key that was never given a handle has none to look up, and a key that was keeps it though it
/// went away.
#[test]
fn a_handle_is_looked_up_without_minting() {
    let mut minter = PortIds::new();
    assert_eq!(minter.get(&"a"), None);
    let first = minter.id_for("a");
    assert_eq!(minter.get(&"a"), Some(first));
    assert_eq!(minter.get(&"b"), None, "looking up mints nothing");
    assert_ne!(minter.id_for("b"), first);
}

/// Two identical devices have two occurrences, so a device that goes keeps the others' keys.
#[test]
fn a_shifted_list_keeps_each_devices_handle() {
    let mut minter = PortIds::new();
    let mut key = |list: &[&'static str]| -> Vec<PortId> {
        with_occurrences(list)
            .into_iter()
            .map(|key| minter.id_for(key))
            .collect()
    };
    let before = key(&["synth", "pad", "pad"]);
    assert_eq!(
        with_occurrences(&["synth", "pad", "pad"]),
        [("synth", 0), ("pad", 0), ("pad", 1)]
    );
    // The synth, which was first in the list, goes: the others shift by one place.
    let after = key(&["pad", "pad"]);
    assert_eq!(after, before[1..]);
}

/// An id gives back the key it was made for, and one that was never made gives nothing.
#[test]
fn an_id_names_its_key() {
    let mut minter = PortIds::new();
    let first = minter.id_for(("a", 1));
    let second = minter.id_for(("a", 2));
    assert_ne!(
        first, second,
        "a key with another second part is another port"
    );
    assert_eq!(minter.key_of(first), Some(&("a", 1)));
    assert_eq!(minter.key_of(second), Some(&("a", 2)));
    assert_eq!(minter.key_of(PortId::from(9)), None);
}
