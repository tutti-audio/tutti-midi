//! The values of a UMP Stream identity that the spec leaves to the caller's policy: a product's
//! version text as a Software Revision Level, a Stream name cut for display, and a random
//! Product Instance Id.

use alloc::borrow::Cow;
use alloc::string::String;
use core::fmt;
use tutti_ump::U7;
use tutti_ump::stream::{Name, ProductInstanceId, SoftwareRevision};
use unicode_normalization::{UnicodeNormalization, is_nfc};

/// Why a text is not a [`SoftwareRevision`]: `major.minor[.patch[.build]]`, each part 0 to 127.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[error("not a software revision: `major.minor[.patch[.build]]`, each part 0 to 127")]
pub struct SoftwareRevisionError;

/// The revision a product's version text names: an app's own version
/// (`env!("CARGO_PKG_VERSION")`) becomes its revision. `major.minor`, `.patch` and `.build`
/// after it if present (a part left out is 0), each 0 to 127. A pre-release or build suffix
/// (`-` or `+` and what follows) is not part of the revision.
///
/// # Errors
///
/// [`SoftwareRevisionError`] for a text that is not `major.minor[.patch[.build]]` or a part
/// above 127.
///
/// # Panics
///
/// Never: the constants are below 128.
///
/// ```
/// use tutti_midi_protocol::parse_software_revision;
///
/// let revision = parse_software_revision("1.2.3").unwrap();
/// assert_eq!(revision.get().map(|byte| byte.get()), [1, 2, 3, 0]);
/// assert!(parse_software_revision("1.128.0").is_err());
/// ```
pub fn parse_software_revision(version: &str) -> Result<SoftwareRevision, SoftwareRevisionError> {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut bytes = [U7::new(0).unwrap(); 4];
    let mut parts = core.split('.');
    for (i, byte) in bytes.iter_mut().enumerate() {
        match parts.next() {
            Some(part) if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) => {
                *byte = part
                    .parse()
                    .ok()
                    .and_then(U7::new)
                    .ok_or(SoftwareRevisionError)?;
            }
            None if i >= 2 => {}
            _ => return Err(SoftwareRevisionError),
        }
    }
    match parts.next() {
        None => Ok(SoftwareRevision::from(bytes)),
        Some(_) => Err(SoftwareRevisionError),
    }
}

/// `major.minor.patch`, with `.build` after it when the build number is not 0: what
/// [`parse_software_revision`] reads back to the same revision.
///
/// ```
/// use tutti_midi_protocol::{SoftwareRevisionDisplay, parse_software_revision};
///
/// let revision = parse_software_revision("1.2").unwrap();
/// assert_eq!(SoftwareRevisionDisplay::new(revision).to_string(), "1.2.0");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoftwareRevisionDisplay(SoftwareRevision);

impl SoftwareRevisionDisplay {
    /// The display of `revision`.
    #[must_use]
    pub const fn new(revision: SoftwareRevision) -> Self {
        Self(revision)
    }
}

impl fmt::Display for SoftwareRevisionDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch, build] = self.0.get().map(U7::get);
        write!(f, "{major}.{minor}.{patch}")?;
        if build != 0 {
            write!(f, ".{build}")?;
        }
        Ok(())
    }
}

/// The name for display: `text` composed to NFC, and cut at the last character boundary
/// within `N` bytes when it is longer. The cut is lossy text for a reader to show, never an
/// identity: two longer names that share a prefix share this name. A name a user typed or a
/// peer sent goes through [`Name::new`], which refuses a longer one.
///
/// `None` for a leading Byte Order Mark or a NUL, which no name holds; never for length.
///
/// ```
/// use tutti_midi_protocol::name_truncated;
/// use tutti_ump::stream::BlockName;
///
/// let name: BlockName = name_truncated(&"a".repeat(200)).unwrap();
/// assert_eq!(name.as_str(), "a".repeat(91));
/// ```
#[must_use]
pub fn name_truncated<const N: usize>(text: &str) -> Option<Name<N>> {
    let composed: Cow<'_, str> = if is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect::<String>())
    };
    let mut end = composed.len().min(N);
    while !composed.is_char_boundary(end) {
        end -= 1;
    }
    // A NUL or a Byte Order Mark in the part that is cut away still refuses the whole text.
    if composed.contains('\0') || composed.starts_with('\u{FEFF}') {
        return None;
    }
    Name::new(&composed[..end])
}

/// A Product Instance Id for a Device that has no serial number to give (M2-104 §7.1.5 "should
/// declare a Product Instance Id"): the 128 `random` bits (from an OS random source) as 32
/// lowercase hex digits, so it is unique per Manufacturer, Family and Model for every
/// practical purpose.
///
/// The Id re-identifies a Device after power cycling only if the Device keeps it: the owner
/// stores the Id and declares the stored one next time, making one only when there is none
/// stored.
///
/// # Panics
///
/// Never: 32 hex digits are printable ASCII within the Id's bound.
///
/// ```
/// use tutti_midi_protocol::random_instance_id;
///
/// assert_eq!(random_instance_id([0xAB; 16]).as_str(), "ab".repeat(16));
/// ```
#[must_use]
pub fn random_instance_id(random: [u8; 16]) -> ProductInstanceId {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut digits = [0u8; 32];
    for (pair, byte) in digits.as_chunks_mut::<2>().0.iter_mut().zip(random) {
        *pair = [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 0xF)]];
    }
    ProductInstanceId::from_bytes(&digits)
        .expect("32 hex digits are printable ASCII within the bound")
}
