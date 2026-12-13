//! [`OsNonceSource`]: random CryptoNonces from the operating system.

use tutti_network_midi::authentication::{CryptoNonce, CryptoNonceError, CryptoNonceSource};

/// Supplies a [`Host`](tutti_network_midi::Host) with random CryptoNonces from the operating system's
/// random number generator.
///
/// A CryptoNonce is a one-time value a Host sends a Client during authenticated Session initiation
/// (M2-124, CryptoNonce). Pass this wherever a [`CryptoNonceSource`] is expected.
///
/// # Errors
///
/// [`nonce`](CryptoNonceSource::nonce) returns [`CryptoNonceError`] if the system cannot provide random
/// bytes.
///
/// # Examples
///
/// ```
/// use tutti_network_midi::authentication::CryptoNonceSource;
/// use tutti_network_midi_udp::OsNonceSource;
///
/// let first = OsNonceSource.nonce().unwrap();
/// let second = OsNonceSource.nonce().unwrap();
/// assert_ne!(first, second);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OsNonceSource;

impl CryptoNonceSource for OsNonceSource {
    fn nonce(&self) -> Result<CryptoNonce, CryptoNonceError> {
        CryptoNonce::from_random_blocks(|| {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|_| CryptoNonceError)?;
            Ok(bytes)
        })
    }
}
