//! [`OsNonceSource`]: random nonces from the operating system.

use tutti_network_midi::{Nonce, NonceError, NonceSource};

/// Supplies a [`Host`](tutti_network_midi::Host) with random nonces from the operating system's
/// random number generator.
///
/// A nonce is a one-time value a Host sends a Client during authenticated Session initiation
/// (M2-124, CryptoNonce). Pass this wherever a [`NonceSource`] is expected.
///
/// # Errors
///
/// [`nonce`](NonceSource::nonce) returns [`NonceError`] if the system cannot provide random
/// bytes.
///
/// # Examples
///
/// ```
/// use tutti_network_midi::NonceSource;
/// use tutti_network_midi_udp::OsNonceSource;
///
/// let first = OsNonceSource.nonce().unwrap();
/// let second = OsNonceSource.nonce().unwrap();
/// assert_ne!(first, second);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OsNonceSource;

impl NonceSource for OsNonceSource {
    fn nonce(&self) -> Result<Nonce, NonceError> {
        Nonce::draw(|| {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|_| NonceError)?;
            Ok(bytes)
        })
    }
}
