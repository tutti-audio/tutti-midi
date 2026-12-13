use super::*;
use crate::address_from_index;
use tutti_ump::NoteNumber;

fn key(index: usize, note: u8) -> NoteKey {
    let address = address_from_index(index).unwrap();
    NoteKey::new(address, NoteNumber::new(note).unwrap())
}

#[test]
fn a_key_is_in_the_set_once_and_the_set_counts_keys() {
    let mut set = KeyBitset::new();
    let k = key(17, 60);
    assert!(set.insert(k));
    assert!(!set.insert(k));
    assert_eq!(set.len(), 1);
    assert!(set.remove(k));
    assert!(!set.remove(k));
    assert!(set.is_empty());
}

#[test]
fn the_keys_come_back_in_key_order_across_every_word() {
    let mut set = KeyBitset::new();
    let keys = [key(255, 127), key(0, 0), key(200, 64), key(0, 1)];
    for k in keys {
        set.insert(k);
    }
    let mut want = keys;
    want.sort();
    assert_eq!(set.iter().collect::<Vec<_>>(), want);
}

#[test]
fn next_after_walks_the_keys_while_they_are_removed() {
    let mut set = KeyBitset::new();
    let keys = [key(0, 5), key(9, 127), key(255, 127)];
    for k in keys {
        set.insert(k);
    }
    let mut walked = Vec::new();
    let mut next = set.first();
    while let Some(k) = next {
        walked.push(k);
        set.remove(k);
        next = set.next_after(k);
    }
    assert_eq!(walked, keys);
    assert!(set.is_empty());
    assert_eq!(set.next_after(key(255, 127)), None);
}

#[test]
fn a_union_counts_the_keys_both_hold_once() {
    let (mut a, mut b) = (KeyBitset::new(), KeyBitset::new());
    let shared = key(3, 10);
    a.insert(shared);
    b.insert(shared);
    b.insert(key(3, 11));
    a.union_with(&b);
    assert_eq!(a.len(), 2);
    a.clear();
    assert!(a.is_empty());
}

/// **`len` follows every change**: it equals the keys the iterator yields after
/// each insert, remove, union and clear.
#[test]
fn the_cached_length_equals_the_keys_iterated() {
    let (mut a, mut b) = (KeyBitset::new(), KeyBitset::new());
    let check = |set: &KeyBitset| {
        assert_eq!(set.len(), set.iter().count());
        assert_eq!(set.iter().len(), set.len());
    };
    for (index, note) in [(0, 0), (0, 1), (40, 7), (255, 127), (40, 7)] {
        a.insert(key(index, note));
        check(&a);
    }
    for (index, note) in [(0, 1), (3, 3), (40, 7)] {
        b.insert(key(index, note));
    }
    a.union_with(&b);
    check(&a);
    a.remove(key(0, 0));
    a.remove(key(0, 0));
    check(&a);
    a.clear();
    check(&a);
}
