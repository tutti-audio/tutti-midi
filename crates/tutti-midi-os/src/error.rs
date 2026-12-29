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
/// The whole crate uses this one type. It converts into an [`io::Error`], so `?` works in a
/// function that returns [`io::Result`].
///
/// # Examples
///
/// Match on the case you can do something about:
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
///
/// The error is `Clone`, so the `error` method of a client or handle can give you the same error
/// again, with its [source](StdError::source). The operating system's own error is that source;
/// its type is not part of this crate's API.
///
/// `Error` is `Send` and `Sync`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Error {
    /// A [`Builder`](crate::Builder) setting was out of range.
    ///
    /// The message is `setting: rule`. The error has no source.
    InvalidInput {
        /// The setting's method name.
        setting: &'static str,
        /// The rule it broke: the range it takes.
        rule: String,
    },
    /// It does not work here. The text says why.
    ///
    /// For instance: the target has no MIDI backend, a cargo feature is off, the system cannot
    /// create a virtual device, or the web has no threads.
    Unsupported(&'static str),
    /// The system's MIDI service is not there.
    Unavailable(Unavailable),
    /// The system refused access to MIDI.
    ///
    /// # Platform-specific behavior
    ///
    /// A web browser gives this, for `NotAllowedError` and `SecurityError`.
    PermissionDenied,
    /// No port has this id, or the port was unplugged.
    ///
    /// A stale id never opens another device.
    NotFound(PortId),
    /// The port does not allow the direction asked for.
    WrongDirection {
        /// The port.
        id: PortId,
        /// The direction the call needed.
        needed: PortDirection,
    },
    /// The port or the system's client is already in use.
    ///
    /// # Platform-specific behavior
    ///
    /// On macOS it also means the process already has a client. Most WinMM drivers give it for a
    /// port another application has open.
    ResourceBusy,
    /// The program has a published port of this name already. Nothing was published.
    ///
    /// `Ports::publish` of `tutti-midi-connection` gives it, and not
    /// [`Client::publish`](crate::Client::publish).
    ///
    /// Names tell the published ports of a program apart, so drop the one that has the name, or
    /// publish under another.
    NameInUse(String),
    /// The Endpoint given to [`Client::publish`](crate::Client::publish) declares no Device
    /// Identity: say who it is with
    /// [`Builder::identity`](tutti_ump::discovery::Builder::identity). Nothing was published.
    NoDeviceIdentity,
    /// The ports are not listed yet: wait for [`Event::Ready`](crate::Event::Ready).
    NotReady,
    /// The destination is full and took only some of the packets.
    ///
    /// Send `&packets[taken..]` again later.
    WouldBlock {
        /// How many of the packets the destination took.
        taken: usize,
    },
    /// A packet is of a kind the port's protocol does not use. Nothing was sent.
    ///
    /// That is message type 0x4 on a MIDI 1.0 port (M2-104 section 3.2), or 0x2 on a MIDI 2.0 port
    /// (section 3.3.1).
    NotInProtocol {
        /// The position of the first such packet.
        index: usize,
        /// The Protocol the port is in.
        protocol: Protocol,
    },
    /// A packet cannot be written as MIDI 1.0 bytes, which the port needs. Nothing was sent.
    ///
    /// See M2-104 section 6.2.
    NoByteStreamForm {
        /// The position of the first such packet.
        index: usize,
    },
    /// One message is longer than the system takes in one send. Nothing was sent.
    ///
    /// A System Exclusive 8 message, for one, can be up to 65 536 bytes on Core MIDI.
    TooLong {
        /// The position of the first packet of the message.
        index: usize,
    },
    /// The client or the handle is closed.
    Closed,
    /// A wait for the system took longer than its limit.
    ///
    /// See [`Builder::close_timeout`](crate::Builder::close_timeout).
    TimedOut {
        /// What it was waiting for.
        waiting_for: &'static str,
        /// The packets an [`Output`](crate::Output) gave up on, which are lost.
        ///
        /// `close` consumes the output, so this is the last place its
        /// [`unsent`](crate::Output::unsent) count can be read. Zero for other waits.
        unsent: Losses,
    },
    /// A callback of the system, the crate's thread or your notify function panicked.
    Panicked,
    /// The system refused to start the thread this crate needs.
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
            Self::NameInUse(name) => write!(f, "a published port is named {name:?} already"),
            Self::NoDeviceIdentity => f.write_str("the Endpoint declares no Device Identity"),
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

/// Why the system's MIDI service is not there.
///
/// `Unavailable` is `Send` and `Sync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unavailable {
    /// The service's API is not installed (the Windows MIDI Services DLL).
    ApiMissing,
    /// The service is installed and not running.
    ServiceNotRunning,
    /// The service exited just as the program connected to it. Ask the user to start the program
    /// again.
    ///
    /// # Platform-specific behavior
    ///
    /// Only macOS gives this. Its MIDI server exits a few seconds after the last program that uses
    /// it. A program that connects in that moment gets no MIDI for as long as it runs (seen on macOS
    /// 26.6), though other programs do.
    ServiceExited,
    /// The browser has no Web MIDI.
    WebMidiMissing,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ApiMissing => "the API is not installed",
            Self::ServiceNotRunning => "the service is not running",
            Self::ServiceExited => "the service exited as the program connected to it",
            Self::WebMidiMissing => "this browser has no Web MIDI",
        })
    }
}

impl Error {
    /// Returns the operating system's error code, if there is one.
    ///
    /// It is `Some` only for [`Error::Os`] and [`Error::Thread`], where the system gave a code. It
    /// is what [`io::Error::raw_os_error`] returns for an I/O error.
    ///
    /// # Platform-specific behavior
    ///
    /// The code is an `errno` value on Linux, an `OSStatus` on macOS, an `MMRESULT` on WinMM and an
    /// `HRESULT` on Windows MIDI Services.
    #[must_use]
    pub fn raw_os_error(&self) -> Option<i32> {
        match self {
            Self::Os { code, .. } => *code,
            Self::Thread(error) => error.raw_os_error(),
            _ => None,
        }
    }

    /// Creates an [`Error::TimedOut`] with no packets lost.
    ///
    /// A [`custom`](crate::custom) backend returns this when its own wait runs out.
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

    /// Records how many packets an output gave up on, in a [`Error::TimedOut`].
    ///
    /// Any other error is returned unchanged.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Error;
    /// use tutti_midi_os::tutti_ump::tutti_units::Losses;
    ///
    /// let error = Error::timed_out("the scheduled packets").with_unsent(Losses::lost(2));
    /// assert!(matches!(error, Error::TimedOut { unsent, .. } if unsent == Losses::lost(2)));
    ///
    /// let other = Error::Closed.with_unsent(Losses::lost(2));
    /// assert!(matches!(other, Error::Closed));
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
    /// [`NoDeviceIdentity`](Self::NoDeviceIdentity),
    /// [`InvalidInput`](Self::InvalidInput)) is a backend's
    /// mistake and is named as one, a call of the system that failed.
    pub(crate) fn into_backend_error(self) -> Self {
        match self {
            Self::NotReady
            | Self::WrongDirection { .. }
            | Self::NotInProtocol { .. }
            | Self::NoByteStreamForm { .. }
            | Self::NoDeviceIdentity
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

    /// Creates an [`Error::Os`] for a failed call of the operating system.
    ///
    /// A [`custom`](crate::custom) backend uses it and keeps the system's own error as the source.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::error::Error as _;
    /// use tutti_midi_os::Error;
    ///
    /// let cause = std::io::Error::other("no such device");
    /// let error = Error::from_os_call("open_device", Some(19), cause);
    /// assert_eq!(error.to_string(), "open_device failed");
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

    /// A failed call of the operating system that reported `error`: [`Error::Os`] naming the
    /// `call`, with the code `error` has, and `error` as the source.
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
/// | `InvalidInput`, `WrongDirection`, `NotInProtocol`, `NoByteStreamForm`, `NoDeviceIdentity`, `TooLong` | `InvalidInput` |
/// | `Unsupported` | `Unsupported` |
/// | `NotFound` | `NotFound` |
/// | `ResourceBusy` | `ResourceBusy` |
/// | `NameInUse` | `AlreadyExists` |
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
            | Error::NoDeviceIdentity
            | Error::TooLong { .. } => io::ErrorKind::InvalidInput,
            Error::Unsupported(_) => io::ErrorKind::Unsupported,
            Error::NotFound(_) => io::ErrorKind::NotFound,
            Error::ResourceBusy => io::ErrorKind::ResourceBusy,
            Error::NameInUse(_) => io::ErrorKind::AlreadyExists,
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
