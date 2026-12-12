//! A product's version text as a Device's Software Revision Level.

use core::fmt;
use tutti_ump::U7;
use tutti_ump::stream::SoftwareRevision;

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
