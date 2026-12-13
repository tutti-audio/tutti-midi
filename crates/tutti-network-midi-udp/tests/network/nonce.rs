//! The nonces of the operating system.

use tutti_network_midi::{Nonce, NonceSource};
use tutti_network_midi_udp::OsNonceSource;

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
