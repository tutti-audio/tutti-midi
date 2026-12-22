use super::*;

fn client_id(n: u8) -> ClientId {
    ClientId::new(n).unwrap()
}

/// A client is this crate's from the moment it is added until its guard drops.
#[test]
fn a_client_is_ours_until_its_guard_drops() {
    let clients = OwnClients::default();
    assert!(!clients.contains(client_id(130)));
    let guard = clients.add(client_id(130));
    assert!(clients.contains(client_id(130)));
    assert!(!clients.contains(client_id(131)));
    drop(guard);
    assert!(!clients.contains(client_id(130)));
}

/// Clones share the set: the thread's and a handle's.
#[test]
fn clones_share_the_set() {
    let clients = OwnClients::default();
    let other = clients.clone();
    let _guard = clients.add(client_id(140));
    assert!(other.contains(client_id(140)));
}

/// A client name is cut to the 63 bytes alsa-lib keeps, whole characters only, suffix kept.
#[test]
fn a_client_name_keeps_its_suffix_and_the_limit() {
    assert_eq!(client_name("synth", " in"), "synth in");
    let long = "a".repeat(80);
    let name = client_name(&long, " out");
    assert_eq!(name.len(), 63);
    assert!(name.ends_with(" out"));
    // 32 two-byte characters, then the suffix: a character is never cut in half.
    let wide = client_name(&"é".repeat(40), " in");
    assert!(wide.len() <= 63 && wide.ends_with(" in"));
    assert!(wide.is_char_boundary(wide.len() - 3));
}
