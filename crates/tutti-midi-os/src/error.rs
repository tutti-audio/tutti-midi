//! [`Error`]: why a call of this crate failed.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::sync::Arc;

use tutti_ump::tutti_units::Losses;

use crate::PortDirection;
use crate::PortHandle;

/// Why a call of this crate failed.
///
/// One type serves the whole crate: [`Builder`](crate::Builder), [`Client`](crate::Client) and
/// the handles return it. It is [`Clone`], so `error()` of a client or handle can return the
/// error that ended it again and again with its [source](StdError::source) intact, and it
/// converts into an [`io::Error`] for a caller that wants one (`io::Error::from(error)`, or `?`
/// in a function that returns `io::Result`). The operating system's own error is kept as the
/// source; its type is not part of this crate's API.
///
/// `Error` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::{Builder, Error};
///
/// match Builder::new().event_capacity(0).open() {
///     Err(Error::InvalidInput { setting, rule }) => {
///         assert_eq!(setting, "event_capacity");
///         println!("{setting} must be {rule}");
///     }
///     Err(error) => println!("{error}"),
///     Ok(client) => drop(client),
/// }
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Error {
    /// A [`Builder`](crate::Builder) setting was refused. The message is `setting: rule`. A setting
    /// is a plain integer, `Duration` or string, so no error of a type underneath explains the
    /// refusal, and the error has no source.
    InvalidInput {
        /// The setting's method name.
        setting: &'static str,
        /// The rule it broke: the range it takes.
        rule: String,
    },
    /// This target has no backend, or the backend's cargo feature is off. The text names which.
    Unsupported(&'static str),
    /// The operating system's MIDI service is not there.
    Unavailable(Unavailable),
    /// The browser refused access to MIDI (`NotAllowedError`, `SecurityError`).
    Denied,
    /// The handle names no port of the client's list. A stale handle never opens another device.
    NotFound(PortHandle),
    /// The port does not allow the direction asked for.
    WrongDirection {
        /// The port.
        handle: PortHandle,
        /// The direction the call needed.
        needed: PortDirection,
    },
    /// Another application holds the port, or this process already has a Core MIDI client.
    ResourceBusy,
    /// The first listing is not complete: wait for [`Event::Ready`](crate::Event::Ready).
    NotReady,
    /// The destination took only part of the packets: `taken` counts the packets it took, and
    /// the call may be repeated for `&packets[taken..]`.
    WouldBlock {
        /// How many of the packets the destination took.
        taken: usize,
    },
    /// A packet has no MIDI 1.0 form and the port is MIDI 1.0 (M2-104 Appendix D.2). Nothing was
    /// sent.
    NoMidi1Form {
        /// The position of the first such packet.
        index: usize,
    },
    /// The client or the handle is closed.
    Closed,
    /// A wait for the system ended at its bound. See
    /// [`Builder::close_timeout`](crate::Builder::close_timeout).
    TimedOut {
        /// What it was waiting for.
        waiting_for: &'static str,
        /// The packets an [`Output`](crate::Output) gave up on at the bound, which are lost with
        /// it (the output is consumed, so this is where its [`unsent`](crate::Output::unsent) is
        /// last given): none for a wait that is not an output's.
        unsent: Losses,
    },
    /// A callback of the operating system, or the thread of this crate, panicked.
    Panicked,
    /// The operating system refused the thread this crate needs.
    Thread(Arc<io::Error>),
    /// A call of the operating system failed.
    Os {
        /// The operating system's name of the call.
        call: &'static str,
        /// The operating system's code, where it gives one.
        code: Option<i32>,
        /// The error of the operating system's binding.
        source: Arc<dyn StdError + Send + Sync>,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { setting, rule } => write!(f, "{setting}: {rule}"),
            Self::Unsupported(what) => write!(f, "not supported here: {what}"),
            Self::Unavailable(why) => write!(f, "the MIDI service is unavailable: {why}"),
            Self::Denied => f.write_str("access to MIDI was denied"),
            Self::NotFound(handle) => write!(f, "no port has handle {}", u64::from(*handle)),
            Self::WrongDirection { handle, needed } => {
                write!(f, "port {} does not allow {needed:?}", u64::from(*handle))
            }
            Self::ResourceBusy => f.write_str("the port or client is held by another user"),
            Self::NotReady => f.write_str("the first listing of ports is not complete"),
            Self::WouldBlock { taken } => {
                write!(f, "the destination is full after {taken} packets")
            }
            Self::NoMidi1Form { index } => write!(f, "packet {index} has no MIDI 1.0 form"),
            Self::Closed => f.write_str("the client or handle is closed"),
            Self::TimedOut { waiting_for, .. } => write!(f, "timed out waiting for {waiting_for}"),
            Self::Panicked => f.write_str("a callback of the MIDI service panicked"),
            Self::Thread(_) => f.write_str("the MIDI thread could not start"),
            Self::Os { call, .. } => write!(f, "{call} failed"),
        }
    }
}

impl StdError for Error {
    /// The error underneath, as its own type: an `io::Error` for [`Error::Thread`], so
    /// `downcast_ref::<io::Error>()` finds it, and the operating system's binding error for
    /// [`Error::Os`].
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Thread(error) => Some(&**error),
            Self::Os { source, .. } => Some(&**source),
            _ => None,
        }
    }
}

/// Why the operating system's MIDI service is not there.
///
/// `Unavailable` is `Send` and `Sync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unavailable {
    /// The service's API is not installed (the Windows MIDI Services DLL).
    ApiMissing,
    /// The service is installed and not running.
    ServiceNotRunning,
    /// The browser has no Web MIDI.
    WebMidiMissing,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ApiMissing => "the API is not installed",
            Self::ServiceNotRunning => "the service is not running",
            Self::WebMidiMissing => "this browser has no Web MIDI",
        })
    }
}

impl StdError for Unavailable {}

impl Error {
    /// The operating system's code of the failed call, as [`io::Error::raw_os_error`] gives it:
    /// `Some` only for [`Error::Os`] where the binding reported one (its code, as the binding
    /// gives it), and for [`Error::Thread`] where the refusal had one.
    #[must_use]
    pub fn raw_os_error(&self) -> Option<i32> {
        match self {
            Self::Os { code, .. } => *code,
            Self::Thread(error) => error.raw_os_error(),
            _ => None,
        }
    }

    /// A wait that reached its bound with no packets given up on.
    pub(crate) fn timed_out(waiting_for: &'static str) -> Self {
        Self::TimedOut {
            waiting_for,
            unsent: Losses::ZERO,
        }
    }

    /// A wait of an output that reached its bound, and the packets it gave up on.
    pub(crate) fn timed_out_unsent(waiting_for: &'static str, unsent: Losses) -> Self {
        Self::TimedOut {
            waiting_for,
            unsent,
        }
    }

    /// A refused setting.
    pub(crate) fn invalid(setting: &'static str, rule: impl Into<String>) -> Self {
        Self::InvalidInput {
            setting,
            rule: rule.into(),
        }
    }

    /// A failed call of the operating system, with the binding's error as the source.
    pub(crate) fn os(
        call: &'static str,
        code: Option<i32>,
        source: impl StdError + Send + Sync + 'static,
    ) -> Self {
        Self::Os {
            call,
            code,
            source: Arc::new(source),
        }
    }
}

/// The kind is the `std` word for the cause: `InvalidInput`, `Unsupported`, `NotFound`,
/// `ResourceBusy`, `WouldBlock`, `PermissionDenied` for
/// [`Error::Denied`], `NotConnected` for the handles that are closed or not ready, and `Other`
/// for the rest. The error is kept as the source.
impl From<Error> for io::Error {
    fn from(error: Error) -> Self {
        let kind = match &error {
            Error::InvalidInput { .. }
            | Error::WrongDirection { .. }
            | Error::NoMidi1Form { .. } => io::ErrorKind::InvalidInput,
            Error::Unsupported(_) => io::ErrorKind::Unsupported,
            Error::NotFound(_) => io::ErrorKind::NotFound,
            Error::ResourceBusy => io::ErrorKind::ResourceBusy,
            Error::WouldBlock { .. } => io::ErrorKind::WouldBlock,
            Error::Denied => io::ErrorKind::PermissionDenied,
            Error::NotReady => io::ErrorKind::NotConnected,
            Error::Closed => io::ErrorKind::BrokenPipe,
            Error::TimedOut { .. } => io::ErrorKind::TimedOut,
            Error::Thread(source) => source.kind(),
            Error::Unavailable(_) | Error::Panicked | Error::Os { .. } => io::ErrorKind::Other,
        };
        Self::new(kind, error)
    }
}

#[cfg(test)]
mod tests;
