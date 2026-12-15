//! The Windows backends, and the choice between them: [`Api`] and [`BuilderExt`].
//!
//! Windows has two operating system MIDI services, and this crate speaks both: Windows MIDI
//! Services (UMP end to end, Windows 11 25H2 or later) and Windows Multimedia, "WinMM" (MIDI 1.0
//! bytes). Each is a cargo feature (`midi-services`, `winmm`); both may be on, and the
//! application chooses between the compiled ones at run time, as `std::os::windows` adds what
//! only Windows has to `std`'s types.

use crate::Builder;

/// Which of Windows' MIDI services a client uses.
///
/// `Api` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::windows::{Api, BuilderExt};
/// use tutti_midi_os::{Builder, Error};
///
/// // Windows MIDI Services if it is there, else Windows Multimedia.
/// let client = match Builder::new().api(Api::MidiServices).open() {
///     Err(Error::Unavailable(_)) => Builder::new().api(Api::WinMm).open(),
///     opened => opened,
/// };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Api {
    /// Windows MIDI Services: UMP end to end, with the service's timestamps. Needs the
    /// `midi-services` feature.
    MidiServices,
    /// Windows Multimedia (`winmm.dll`): MIDI 1.0 bytes. Needs the `winmm` feature.
    WinMm,
}

/// The Windows-only settings of a [`Builder`].
pub trait BuilderExt {
    /// Chooses the service the client uses. Unspecified, it is Windows MIDI Services if that is
    /// compiled in, else WinMM if that is, else [`Error::Unsupported`](crate::Error::Unsupported).
    /// A named `Api` whose cargo feature is off is `Unsupported` by name at
    /// [`open`](Builder::open).
    ///
    /// There is no silent fallback: when Windows MIDI Services is missing or stopped, `open`
    /// returns [`Error::Unavailable`](crate::Error::Unavailable) and the application may try
    /// again with `Api::WinMm`.
    #[must_use]
    fn api(self, api: Api) -> Self;
}

impl BuilderExt for Builder {
    fn api(mut self, api: Api) -> Self {
        self.api = Some(api);
        self
    }
}
