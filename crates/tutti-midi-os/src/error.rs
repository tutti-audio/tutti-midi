//! [`Error`]: why a call of this crate failed.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::sync::Arc;

use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;

use crate::PortDirection;
use crate::PortId;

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
    /// The operation is not available here: the target has no backend, the backend's cargo
    /// feature is off, the system cannot publish a virtual Endpoint, or the web has no threads.
    /// The text says which.
    Unsupported(&'static str),
    /// The operating system's MIDI service is not there.
    Unavailable(Unavailable),
    /// The browser refused access to MIDI (`NotAllowedError`, `SecurityError`).
    PermissionDenied,
    /// The id names no port of the client's list. A stale id never opens another device.
    NotFound(PortId),
    /// The port does not allow the direction asked for.
    WrongDirection {
        /// The port.
        id: PortId,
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
    /// A packet is of a message type the Protocol the port is in does not use: Type 0x4 on a MIDI
    /// 1.0 port (M2-104 section 3.2), Type 0x2 on a MIDI 2.0 port (section 3.3.1). Nothing was
    /// sent.
    NotInProtocol {
        /// The position of the first such packet.
        index: usize,
        /// The Protocol the port is in.
        protocol: Protocol,
    },
    /// A packet has no bytes on the MIDI 1.0 byte stream the port is (M2-104 section 6.2). Nothing
    /// was sent.
    NoByteStreamForm {
        /// The position of the first such packet.
        index: usize,
    },
    /// A message is longer than the system takes in one send, so none of the call was sent: the
    /// message starts at the packet at `index` (a System Exclusive 8 message, for one, can be as
    /// long as 65 536 bytes on Core MIDI).
    TooLong {
        /// The position of the first packet of the message.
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
            Self::PermissionDenied => f.write_str("access to MIDI was denied"),
            Self::NotFound(id) => write!(f, "no port has id {id}"),
            Self::WrongDirection { id, needed } => {
                write!(f, "port {id} does not allow {needed}")
            }
            Self::ResourceBusy => f.write_str("the port or client is in use by another user"),
            Self::NotReady => f.write_str("the first listing of ports is not complete"),
            Self::WouldBlock { taken } => {
                write!(f, "the destination is full after {taken} packets")
            }
            Self::NotInProtocol { index, protocol } => {
                write!(
                    f,
                    "packet {index} is of a message type {protocol} does not use"
                )
            }
            Self::NoByteStreamForm { index } => {
                write!(f, "packet {index} has no bytes on a MIDI 1.0 byte stream")
            }
            Self::TooLong { index } => {
                write!(
                    f,
                    "the message at packet {index} is longer than one send takes"
                )
            }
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

    /// A wait that reached its bound with no packets given up on: [`Error::TimedOut`] naming what
    /// the call waited for.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Error;
    ///
    /// let error = Error::timed_out("the device to confirm the close");
    /// assert_eq!(error.to_string(), "timed out waiting for the device to confirm the close");
    /// ```
    #[must_use]
    pub fn timed_out(waiting_for: &'static str) -> Self {
        Self::TimedOut {
            waiting_for,
            unsent: Losses::ZERO,
        }
    }

    /// This error with `unsent` as the packets an [`Output`](crate::Output)'s wait gave up on, which
    /// `close` reports because the output is consumed. Any error but [`Error::TimedOut`] is
    /// returned as it is.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Error;
    /// use tutti_midi_os::tutti_ump::tutti_units::Losses;
    ///
    /// let error = Error::timed_out("the scheduled packets to be delivered").with_unsent(Losses::lost(2));
    /// assert!(matches!(error, Error::TimedOut { unsent, .. } if unsent == Losses::lost(2)));
    /// ```
    #[must_use]
    pub fn with_unsent(self, unsent: Losses) -> Self {
        match self {
            Self::TimedOut { waiting_for, .. } => Self::TimedOut {
                waiting_for,
                unsent,
            },
            other => other,
        }
    }

    /// The error a backend returned, as the crate reports it: an error only this crate gives
    /// ([`NotReady`](Self::NotReady), [`WrongDirection`](Self::WrongDirection),
    /// [`NotInProtocol`](Self::NotInProtocol), [`NoByteStreamForm`](Self::NoByteStreamForm),
    /// [`InvalidInput`](Self::InvalidInput)) is a backend's
    /// mistake and is named as one, a call of the system that failed.
    pub(crate) fn into_backend_error(self) -> Self {
        match self {
            Self::NotReady
            | Self::WrongDirection { .. }
            | Self::NotInProtocol { .. }
            | Self::NoByteStreamForm { .. }
            | Self::InvalidInput { .. } => Self::backend_mistake(format!(
                "the backend returned `{self}`, which only the crate gives"
            )),
            other => other,
        }
    }

    /// An error of a backend that broke the contract of its traits.
    pub(crate) fn backend_mistake(what: String) -> Self {
        Self::from_os_call("backend", None, io::Error::other(what))
    }

    /// A refused setting.
    pub(crate) fn invalid(setting: &'static str, rule: impl Into<String>) -> Self {
        Self::InvalidInput {
            setting,
            rule: rule.into(),
        }
    }

    /// A failed call of the operating system: [`Error::Os`] naming the `call`, with its `code`
    /// where the system gives one and the binding's error as the source.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::error::Error as _;
    /// use tutti_midi_os::Error;
    ///
    /// let cause = std::io::Error::other("no such device");
    /// let error = Error::from_os_call("open_device", Some(19), cause);
    /// assert_eq!(error.raw_os_error(), Some(19));
    /// assert!(error.source().is_some());
    /// ```
    #[must_use]
    pub fn from_os_call(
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

    /// A failed call of the operating system that reported `error`: [`Error::Os`] naming the `call`,
    /// with the code `error` has, and `error` as the source.
    #[cfg_attr(
        not(any(all(target_os = "linux", alsa_backend), test)),
        expect(dead_code, reason = "ALSA's backend makes `io::Error`s")
    )]
    pub(crate) fn from_io(call: &'static str, error: io::Error) -> Self {
        Self::from_os_call(call, error.raw_os_error(), error)
    }
}

/// Converts to the [`io::ErrorKind`] closest in meaning, and keeps the error as the source of the
/// [`io::Error`]:
///
/// | `Error` | `io::ErrorKind` |
/// |---|---|
/// | `InvalidInput`, `WrongDirection`, `NotInProtocol`, `NoByteStreamForm`, `TooLong` | `InvalidInput` |
/// | `Unsupported` | `Unsupported` |
/// | `NotFound` | `NotFound` |
/// | `ResourceBusy` | `ResourceBusy` |
/// | `WouldBlock` | `WouldBlock` |
/// | `PermissionDenied` | `PermissionDenied` |
/// | `NotReady` | `NotConnected` |
/// | `Closed` | `BrokenPipe` |
/// | `TimedOut` | `TimedOut` |
/// | `Thread` | the kind of the `io::Error` it holds |
/// | `Unavailable`, `Panicked`, `Os` | `Other` |
impl From<Error> for io::Error {
    fn from(error: Error) -> Self {
        let kind = match &error {
            Error::InvalidInput { .. }
            | Error::WrongDirection { .. }
            | Error::NotInProtocol { .. }
            | Error::NoByteStreamForm { .. }
            | Error::TooLong { .. } => io::ErrorKind::InvalidInput,
            Error::Unsupported(_) => io::ErrorKind::Unsupported,
            Error::NotFound(_) => io::ErrorKind::NotFound,
            Error::ResourceBusy => io::ErrorKind::ResourceBusy,
            Error::WouldBlock { .. } => io::ErrorKind::WouldBlock,
            Error::PermissionDenied => io::ErrorKind::PermissionDenied,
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
