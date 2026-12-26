//! [`OsNonceSource`]: random CryptoNonces from the operating system.

use tutti_network_midi::authentication::{CryptoNonce, CryptoNonceError, CryptoNonceSource};

/// Supplies a [`Host`](tutti_network_midi::Host) with random CryptoNonces from the operating
/// system's random number generator.
///
/// A CryptoNonce is the one-time value a Host sends a Client to start authentication: 16 random
/// bytes (M2-124 section 6.7, "Invitation Reply: Authentication Required"). Pass this wherever a
/// [`CryptoNonceSource`] is expected; [`NetworkLink::host`](crate::NetworkLink::host) and
/// [`Builder::host`](crate::Builder::host) already use it.
///
/// # Errors
///
/// [`nonce`](CryptoNonceSource::nonce) returns [`CryptoNonceError`] if the system cannot provide
/// random bytes.
///
/// # Platform-specific behavior
///
/// The bytes come from the `getrandom` crate, which asks the system's generator: the
/// `getrandom` system call on Linux, for example. Its documentation lists each system's source.
///
/// # Examples
///
/// ```
/// use tutti_network_midi_udp::tutti_network_midi::authentication::CryptoNonceSource;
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
