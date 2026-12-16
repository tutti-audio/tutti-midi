//! [`Backend`]: which of the operating system's MIDI services a client uses.

use std::sync::Arc;

use crate::custom::{ClientInterface, Context};
use crate::{Builder, Error};

/// One of the operating system's MIDI services, in its own words: the backend a [`Client`] talks
/// to.
///
/// A target has one service, or on Windows two. [`Backend::available`] lists the ones this build
/// compiled, the first of them is the default, and [`Builder::backend`] chooses another. A backend
/// outside this crate is not listed: [`Builder::custom`] plugs it in, and
/// [`Client::backend`](crate::Client::backend) is `None` for it. A service this
/// build did not compile (its cargo feature is off, or alsa-lib was too old when the crate was
/// built) is [`Error::Unsupported`] by name when the client opens, and
/// there is never a fallback to another: when Windows MIDI Services is missing or stopped, `open`
/// is reported as [`Error::Unavailable`] (by `open` where the system says so at once, else by [`Client::error`](crate::Client::error) and the hook) and the application may open WinMM itself.
///
/// `Backend` is `Send` and `Sync`.
///
/// | Service | Target | Cargo feature | Speaks | Thread of this crate | `send_at` |
/// |---|---|---|---|---|---|
/// | `Alsa` | Linux | none; alsa-lib 1.2.13 or newer when built | UMP | one, polls the sequencer | the kernel's queue |
/// | `MidiServices` | Windows | `midi-services` (default) | UMP, MIDI 1.0 and 2.0 | two: one the client owns, which waits for the service to start, and the thread that starts it; the API's threads deliver after | the service schedules it, within a window it sets (20 s on Windows 11 25H2 with Preview 15, as measured) |
/// | `WinMm` | Windows | `winmm` | MIDI 1.0 bytes, packed into UMP and back | one: lists every [`list_interval`](Builder::list_interval), owns the outputs, writes scheduled packets when due | this crate schedules it, up to [`scheduled_capacity`](Builder::scheduled_capacity) packets |
///
/// On Windows MIDI Services a port is one endpoint, which reads and writes; on WinMM it is one input
/// or one output of a driver, and another application that holds a port is
/// [`Error::ResourceBusy`] on most drivers. Neither Windows service
/// publishes an Endpoint.
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::{Backend, Builder, Error};
///
/// // The first service that opens: one that is missing or stopped is `Unavailable`, and the
/// // application, not the crate, goes on to the next. (Windows MIDI Services says so through
/// // `Client::error` once it has tried to start, so a client that did not open is read there.)
/// let mut opened = None;
/// for backend in Backend::available() {
///     match Builder::new().backend(*backend).open() {
///         Err(Error::Unavailable(_)) => continue,
///         result => {
///             opened = Some(result);
///             break;
///         }
///     }
/// }
/// ```
///
/// [`Client`]: crate::Client
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Backend {
    /// ALSA's UMP sequencer, on Linux.
    #[cfg(target_os = "linux")]
    Alsa,
    /// Core MIDI, on macOS: UMP end to end, with the host clock's timestamps.
    #[cfg(target_os = "macos")]
    CoreMidi,
    /// Web MIDI, on `wasm32-unknown-unknown`: MIDI 1.0 bytes, on the page thread.
    #[cfg(web_backend)]
    WebMidi,
    /// Windows MIDI Services: UMP end to end, with the service's timestamps. Needs the
    /// `midi-services` feature.
    #[cfg(windows)]
    MidiServices,
    /// Windows Multimedia (`winmm.dll`): MIDI 1.0 bytes. Needs the `winmm` feature.
    #[cfg(windows)]
    WinMm,
}

impl Backend {
    /// The services this build compiled, in the order of preference: the first is what a client
    /// opens with no [`Builder::backend`]. Empty where no service is compiled (a target with no
    /// backend yet, Linux without alsa-lib 1.2.13 or newer, Windows with neither feature).
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Backend;
    ///
    /// for backend in Backend::available() {
    ///     println!("{backend:?}");
    /// }
    /// ```
    #[must_use]
    pub fn available() -> &'static [Backend] {
        const COMPILED: &[Backend] = &[
            #[cfg(all(target_os = "linux", alsa_backend))]
            Backend::Alsa,
            #[cfg(target_os = "macos")]
            Backend::CoreMidi,
            #[cfg(web_backend)]
            Backend::WebMidi,
            #[cfg(services_backend)]
            Backend::MidiServices,
            #[cfg(winmm_backend)]
            Backend::WinMm,
        ];
        COMPILED
    }

    /// Why this service is refused when this build did not compile it.
    pub(crate) fn refusal(self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::Alsa => "ALSA: this build had no alsa-lib 1.2.13 or newer",
            #[cfg(target_os = "macos")]
            Self::CoreMidi => "Core MIDI: not built",
            #[cfg(web_backend)]
            Self::WebMidi => "Web MIDI: not built",
            #[cfg(windows)]
            Self::MidiServices => "Windows MIDI Services: the `midi-services` feature is off",
            #[cfg(windows)]
            Self::WinMm => "WinMM: the `winmm` feature is off",
        }
    }
}

/// Which backend a client opens: the one `requested` names if it is among `available`, else, with
/// none named, the first of them.
///
/// # Errors
///
/// [`Error::Unsupported`] naming the backend that is not compiled, or, with no backend named, why
/// none is.
pub(crate) fn chosen(requested: Option<Backend>, available: &[Backend]) -> Result<Backend, Error> {
    match requested {
        Some(backend) if available.contains(&backend) => Ok(backend),
        Some(backend) => Err(Error::Unsupported(backend.refusal())),
        None => available.first().copied().ok_or(Error::Unsupported(NONE)),
    }
}

/// Why a target compiles no backend.
#[cfg(target_os = "linux")]
const NONE: &str = "no ALSA backend: this build had no alsa-lib 1.2.13 or newer";
#[cfg(windows)]
const NONE: &str =
    "no Windows MIDI backend: neither the `midi-services` nor the `winmm` feature is on";
#[cfg(not(any(target_os = "linux", windows)))]
const NONE: &str = "no MIDI backend for this target";

/// Opens the built-in backend `backend`, which `chosen` found compiled.
pub(crate) fn open(backend: Backend, context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    match backend {
        #[cfg(all(target_os = "linux", alsa_backend))]
        Backend::Alsa => crate::backend::alsa::open(context),
        #[cfg(target_os = "macos")]
        Backend::CoreMidi => crate::backend::core_midi::open(context),
        #[cfg(web_backend)]
        Backend::WebMidi => crate::backend::web_midi::open(context),
        #[cfg(services_backend)]
        Backend::MidiServices => crate::backend::midi_services::open(context),
        #[cfg(winmm_backend)]
        Backend::WinMm => crate::backend::winmm::open(context),
        #[allow(
            unreachable_patterns,
            reason = "every compiled backend has an arm above"
        )]
        _ => {
            let _ = context;
            Err(Error::Unsupported(backend.refusal()))
        }
    }
}

impl Builder {
    /// Chooses the service the client uses, one of those [`Backend::available`] lists. Unspecified, it
    /// is the first of them. A service this build did not compile is [`Error::Unsupported`] by name
    /// at [`open`](Self::open), never replaced by another. Together with [`custom`](Self::custom) it
    /// is [`Error::InvalidInput`].
    ///
    /// [`Error::Unsupported`]: crate::Error::Unsupported
    pub fn backend(mut self, backend: Backend) -> Self {
        self.backend = Some(backend);
        self
    }
}

#[cfg(test)]
mod tests;
