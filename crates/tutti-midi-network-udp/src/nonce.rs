//! The nonces of the operating system's random bytes.

use tutti_midi_network::{Nonce, NonceSource, NonceUnavailable};

/// The [`NonceSource`] of an application: each nonce is drawn from the operating system's random
/// bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OsNonceSource;

impl NonceSource for OsNonceSource {
    fn nonce(&self) -> Result<Nonce, NonceUnavailable> {
        Nonce::draw(|| {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|_| NonceUnavailable)?;
            Ok(bytes)
        })
    }
}
