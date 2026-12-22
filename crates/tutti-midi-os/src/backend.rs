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

/// An operating system's MIDI interface that a [`Client`] can use: ALSA, Core MIDI, Windows MIDI
/// Services, WinMM or Web MIDI.
///
/// A target has one backend, or on Windows two. [`Backend::available`] lists the ones this build
/// includes, the first of them is the default, and [`Builder::backend`] chooses another. A backend
/// of your own is not listed: [`Builder::custom`] plugs it in, and
/// [`Client::backend`](crate::Client::backend) is `None` for it.
///
/// # Choosing a backend
///
/// A backend this build does not include (its cargo feature is off, or alsa-lib was too old when
/// the crate was built) is refused with [`Error::Unsupported`] when the client opens. Nothing falls
/// back to another backend. When Windows MIDI Services is missing or stopped, [`Builder::open`]
/// returns [`Error::Unavailable`] if the system says so at once, and otherwise the client ends with
/// it ([`Client::error`](crate::Client::error), and the [`Builder::notify`] function is called);
/// the application may then open WinMM with [`Builder::backend`].
///
/// | Backend | Target | Cargo feature | Speaks | Thread of this crate | `send_at` of an [`Output`](crate::Output) |
/// |---|---|---|---|---|---|
/// | `Alsa` | Linux | none; alsa-lib 1.2.13 or newer when built | UMP | one, polls the sequencer | the kernel's queue holds the packets |
/// | `CoreMidi` | macOS 15 and later | none | UMP | one, runs Core MIDI's run loop for the rest of the process and is never joined | Core MIDI holds the packets, up to [`scheduled_capacity`](Builder::scheduled_capacity) |
/// | `MidiServices` | Windows | `midi-services` (default) | UMP, MIDI 1.0 and 2.0 | two, only while the service starts: one the client owns that waits for the start, and one that starts the service; the API's own threads deliver after | the service holds the packets, within a window it sets, up to [`scheduled_capacity`](Builder::scheduled_capacity) |
/// | `WinMm` | Windows | `winmm` | MIDI 1.0 bytes, packed into UMP and back | one: lists the ports every [`list_interval`](Builder::list_interval), owns the outputs, writes scheduled packets when they are due | this crate holds the packets, up to [`scheduled_capacity`](Builder::scheduled_capacity) |
/// | `WebMidi` | `wasm32-unknown-unknown` | none | MIDI 1.0 bytes, packed into UMP and back | none: it runs on the page's thread | the browser holds the packets: `send(data, timestamp)` |
///
/// On Windows MIDI Services a port is one endpoint, which reads and writes. On WinMM a port is one
/// input or one output of a driver, and most drivers refuse a port that another application has
/// open with [`Error::ResourceBusy`]. Neither Windows backend publishes a virtual Endpoint.
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::{Backend, Builder, Error};
///
/// // The first backend that opens: one that is missing or stopped is `Unavailable`, and the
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
    /// The backends this build includes, most preferred first. [`Builder::open`] uses the first
    /// when [`Builder::backend`] is not called. The slice is empty where no backend is built: a
    /// target with none, Linux without alsa-lib 1.2.13 or newer, Windows with neither feature.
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
    /// Chooses the backend the client uses, one of those [`Backend::available`] lists. Without
    /// this call the first of them is used.
    ///
    /// [`open`](Self::open) returns [`Error::Unsupported`], naming the backend, if this build does
    /// not include it, and never uses another in its place. Together with
    /// [`custom`](Self::custom) it is [`Error::InvalidInput`].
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
