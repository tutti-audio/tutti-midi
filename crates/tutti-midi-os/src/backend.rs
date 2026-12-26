//! [`Backend`] and the backends it names, each an implementation of the traits of
//! [`custom`](crate::custom):
//!
//! - Linux with alsa-lib 1.2.13 or newer at build time: ALSA's UMP sequencer (`alsa`).
//! - macOS: Core MIDI (`core_midi`).
//! - `wasm32-unknown-unknown`: Web MIDI (`web_midi`), on the page thread.
//! - Windows: Windows MIDI Services (`midi_services`, the `midi-services` feature) and WinMM
//!   (`winmm`, the `winmm` feature), either or both, chosen at run time.

use std::fmt;
use std::sync::Arc;

use crate::custom::{ClientInterface, Context};
use crate::{Builder, Error};

/// The name of the thread a backend runs.
#[cfg(not(web_backend))]
#[allow(
    dead_code,
    reason = "a build may include no backend, or one with no thread"
)]
pub(crate) const THREAD_NAME: &str = "tutti-midi-os";

/// One of the operating system's MIDI interfaces, such as ALSA or Core MIDI.
///
/// You need this only on Windows, which has two, or to report which one is in use.
/// [`Backend::available`] lists the ones this build includes. The first is the default, and
/// [`Builder::backend`] chooses another. A backend of your own ([`Builder::custom`]) is not listed,
/// and [`Client::backend`](crate::Client::backend) is `None` for it.
///
/// # Examples
///
/// Name what this build can use:
///
/// ```
/// use tutti_midi_os::Backend;
///
/// for backend in Backend::available() {
///     println!("{backend}");
/// }
/// ```
///
/// Nothing falls back from one backend to another. Your program does that, for instance by trying
/// each in turn:
///
/// ```no_run
/// use tutti_midi_os::{Backend, Builder, Error};
///
/// let mut opened = None;
/// for backend in Backend::available() {
///     match Builder::new().backend(*backend).open() {
///         // Missing or stopped: try the next one.
///         Err(Error::Unavailable(_)) => continue,
///         result => {
///             opened = Some(result);
///             break;
///         }
///     }
/// }
/// ```
///
/// Windows MIDI Services may only find out after it has tried to start. Then `open` succeeds and
/// the client ends with [`Error::Unavailable`] ([`Client::error`](crate::Client::error)).
///
/// # What each backend does
///
/// | Backend | Target | Speaks | Needs |
/// |---|---|---|---|
/// | `Alsa` | Linux | UMP | alsa-lib 1.2.13 or newer when built |
/// | `CoreMidi` | macOS 15 and later | UMP | nothing |
/// | `MidiServices` | Windows | UMP, MIDI 1.0 and 2.0 | the `midi-services` feature (default) |
/// | `WinMm` | Windows | MIDI 1.0 bytes, turned into UMP and back | the `winmm` feature |
/// | `WebMidi` | `wasm32-unknown-unknown` | MIDI 1.0 bytes, turned into UMP and back | nothing |
///
/// On macOS 15 and later the system discovers UMP Endpoints, Function Blocks and MIDI-CI devices
/// itself. The backend reads what it found and sends no UMP Stream discovery.
///
/// On Windows MIDI Services a port is one endpoint, which reads and writes. On WinMM a port is one
/// input or one output, and most drivers refuse one that another application has open
/// ([`Error::ResourceBusy`]). Neither Windows backend creates a virtual device.
///
/// # Threads and scheduled packets
///
/// The last column says who keeps the packets of [`Output::send_at`](crate::Output::send_at).
///
/// | Backend | Threads of this crate | Scheduled packets |
/// |---|---|---|
/// | `Alsa` | one, polls the sequencer | the kernel's queue |
/// | `CoreMidi` | one, for Core MIDI's run loop, never joined | Core MIDI |
/// | `MidiServices` | two, only while the service starts | the service, within a window it sets |
/// | `WinMm` | one, lists ports, owns outputs, sends on time | this crate |
/// | `WebMidi` | none | the browser |
///
/// For `CoreMidi`, `MidiServices` and `WinMm` the number waiting is limited by
/// [`scheduled_capacity`](Builder::scheduled_capacity).
///
/// [`Client`]: crate::Client
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Backend {
    /// ALSA's UMP sequencer, on Linux.
    #[cfg(target_os = "linux")]
    Alsa,
    /// Core MIDI, on macOS.
    #[cfg(target_os = "macos")]
    CoreMidi,
    /// Web MIDI, in a web browser.
    #[cfg(web_backend)]
    WebMidi,
    /// Windows MIDI Services. Needs the `midi-services` feature.
    #[cfg(windows)]
    MidiServices,
    /// Windows Multimedia (`winmm.dll`). Needs the `winmm` feature.
    #[cfg(windows)]
    WinMm,
}

impl Backend {
    /// Returns the backends this build includes, the preferred one first.
    ///
    /// [`Builder::open`] uses the first unless you call [`Builder::backend`]. The slice is empty where
    /// there is none. See the [type's example](Backend#examples).
    ///
    /// # Platform-specific behavior
    ///
    /// Linux has one backend, and none with an alsa-lib older than 1.2.13. Windows can have two,
    /// chosen by cargo features. macOS and web browsers have one.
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

    /// The name of the service as its maker writes it.
    fn name(self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::Alsa => "ALSA",
            #[cfg(target_os = "macos")]
            Self::CoreMidi => "Core MIDI",
            #[cfg(web_backend)]
            Self::WebMidi => "Web MIDI",
            #[cfg(windows)]
            Self::MidiServices => "Windows MIDI Services",
            #[cfg(windows)]
            Self::WinMm => "WinMM",
        }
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

/// The name of the service: `ALSA`, `Core MIDI`, `Web MIDI`, `Windows MIDI Services` or `WinMM`.
impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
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
    /// Chooses the backend the client uses.
    ///
    /// Choose one that [`Backend::available`] lists; see
    /// [`Backend`](crate::Backend#examples).
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::Unsupported`] if this build does not include `backend`,
    /// and [`Error::InvalidInput`] if [`custom`](Self::custom) was called too.
    ///
    /// [`Error::Unsupported`]: crate::Error::Unsupported
    /// [`Error::InvalidInput`]: crate::Error::InvalidInput
    pub fn backend(mut self, backend: Backend) -> Self {
        self.backend = Some(backend);
        self
    }
}

#[cfg(all(target_os = "linux", alsa_backend))]
pub(crate) mod alsa;
// Core MIDI's pure part, the retry schedule of its client's start, is tested on every target.
#[cfg(any(target_os = "macos", test))]
pub(crate) mod core_midi;
// Its pure parts (the times a service schedules, the ports winmm lists) are tested on every target.
#[cfg(any(services_backend, test))]
pub(crate) mod midi_services;
// Its pure parts (the failures it maps, the names and times it reads) are tested on every target.
#[cfg(any(web_backend, test))]
pub(crate) mod web_midi;
#[cfg(any(winmm_backend, test))]
pub(crate) mod winmm;

#[cfg(test)]
mod tests;
