//! The nonces of the operating system.

use tutti_midi_network_udp::OsNonceSource;
use tutti_network_midi::{Nonce, NonceSource};

#[test]
fn random_nonces_are_valid_and_differ() {
    let source = OsNonceSource;
    let nonce = source.nonce().unwrap();
    assert!(Nonce::new(nonce.get()).is_some());
    assert_ne!(
        source.nonce().unwrap(),
        source.nonce().unwrap(),
        "two random nonces differ"
    );
}
