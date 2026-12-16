//! [`Error`]: why a call of this crate failed.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::sync::Arc;
use tutti_network_midi::discovery::{self, HostnameError};
use tutti_network_midi::session::SendError;
use tutti_ump::unicode::BoundedTextError;

/// The error of this crate: a setting was refused, a socket or thread failed, a link is closed, or
/// mDNS discovery failed.
///
/// One type serves the whole crate: [`Builder`](crate::Builder), [`NetworkLink`](crate::NetworkLink)
/// and the [`mdns`](crate::mdns) module return it. It is [`Clone`], so
/// [`NetworkLink::error`](crate::NetworkLink::error) can return the error that ended a link again
/// and again with its [source](StdError::source) intact, and it converts into an [`io::Error`] for
/// a caller that wants one (`io::Error::from(error)`, or `?` in a function that returns
/// `io::Result`).
///
/// `Error` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// use tutti_network_midi::EndpointIdentity;
/// use tutti_network_midi_udp::{Builder, Error};
///
/// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
/// match Builder::new().event_capacity(0).connect("192.168.1.20:5673", identity) {
///     Err(Error::InvalidInput { setting, rule, .. }) => {
///         eprintln!("{setting} must be {rule}");
///     }
///     Err(Error::Socket(e)) => eprintln!("the socket failed: {e}"),
///     Err(e) => eprintln!("{e}"),
///     Ok(link) => drop(link),
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Error {
    /// A [`Builder`](crate::Builder) setting, or an address, was refused. The message is
    /// `setting: rule`.
    InvalidInput {
        /// The setting's method name, or the name of the address argument.
        setting: &'static str,
        /// The rule it broke: the range of its type, or what must be true.
        rule: String,
        /// The error of the range-checked type underneath, if there is one.
        source: Option<Arc<dyn StdError + Send + Sync>>,
    },
    /// The Client or Host has no Session in the Established state, so it did not send the packets.
    /// The cause is a [`SendError`].
    Endpoint(SendError),
    /// An operation on the UDP socket failed: binding it, getting its address, reading from it or
    /// sending on it. The [`io::Error`] is the [`source`](StdError::source).
    Socket(Arc<io::Error>),
    /// The link is closed.
    Closed,
    /// The operating system could not start the link's thread. The [`io::Error`] is the
    /// [`source`](StdError::source).
    Thread(Arc<io::Error>),
    /// The link's thread panicked. The link is closed.
    Panicked,
    /// The mDNS library failed, for example because it could not open a network socket;
    /// [`source`](StdError::source) is its error.
    Mdns(mdns_sd::Error),
    /// The host name cannot be used in a DNS record, for example it is not ASCII.
    Hostname(HostnameError),
    /// A DNS-SD TXT record (the key and value text a Host publishes) lacks a required key or has an
    /// invalid value, so it does not describe a Network MIDI 2.0 Host.
    Discovery(Arc<discovery::Error>),
    /// The Host's service instance name is longer than a DNS label allows (63 bytes).
    ServiceInstanceName(BoundedTextError),
    /// The service was found but lists no IP address to connect to.
    NoAddress,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { setting, rule, .. } => write!(f, "{setting}: {rule}"),
            Self::Endpoint(_) => f.write_str("no session is established"),
            Self::Socket(_) => f.write_str("the socket failed"),
            Self::Closed => f.write_str("the link is closed"),
            Self::Thread(_) => f.write_str("the link's thread could not start"),
            Self::Panicked => f.write_str("the link's thread panicked"),
            Self::Mdns(_) => f.write_str("mDNS failed"),
            Self::Hostname(_) => f.write_str("the host name cannot be used in a DNS record"),
            Self::Discovery(_) => f.write_str("the TXT record does not describe a Host"),
            Self::ServiceInstanceName(_) => {
                f.write_str("the service instance name is not a DNS label")
            }
            Self::NoAddress => f.write_str("the service has no address"),
        }
    }
}

impl StdError for Error {
    /// The error underneath, as its own type: an `io::Error` for [`Error::Socket`] and
    /// [`Error::Thread`], so `downcast_ref::<io::Error>()` finds it.
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::InvalidInput { source, .. } => {
                source.as_deref().map(|e| e as &(dyn StdError + 'static))
            }
            Self::Endpoint(e) => Some(e),
            Self::Socket(e) | Self::Thread(e) => Some(&**e),
            Self::Mdns(e) => Some(e),
            Self::Hostname(e) => Some(e),
            Self::Discovery(e) => Some(&**e),
            Self::ServiceInstanceName(e) => Some(e),
            Self::Closed | Self::Panicked | Self::NoAddress => None,
        }
    }
}

impl Error {
    /// A refused setting with the error of its range-checked type.
    pub(crate) fn refused(
        setting: &'static str,
        rule: impl Into<String>,
        source: impl StdError + Send + Sync + 'static,
    ) -> Self {
        Self::InvalidInput {
            setting,
            rule: rule.into(),
            source: Some(Arc::new(source)),
        }
    }

    /// A refused setting that has no error of a type under it.
    pub(crate) fn invalid(setting: &'static str, rule: impl Into<String>) -> Self {
        Self::InvalidInput {
            setting,
            rule: rule.into(),
            source: None,
        }
    }

    /// An error of the socket.
    pub(crate) fn socket(error: io::Error) -> Self {
        Self::Socket(Arc::new(error))
    }

    /// An error of starting the thread.
    pub(crate) fn thread(error: io::Error) -> Self {
        Self::Thread(Arc::new(error))
    }
}

impl From<mdns_sd::Error> for Error {
    fn from(error: mdns_sd::Error) -> Self {
        Self::Mdns(error)
    }
}

impl From<HostnameError> for Error {
    fn from(error: HostnameError) -> Self {
        Self::Hostname(error)
    }
}

impl From<BoundedTextError> for Error {
    fn from(error: BoundedTextError) -> Self {
        Self::ServiceInstanceName(error)
    }
}

impl From<discovery::Error> for Error {
    fn from(error: discovery::Error) -> Self {
        Self::Discovery(Arc::new(error))
    }
}

impl From<Error> for io::Error {
    /// Keeps the error as the [`io::Error`]'s source. The kind is the socket's or the thread's
    /// own for [`Error::Socket`] and [`Error::Thread`], `InvalidInput` for a refused setting, host
    /// name or instance name, `NotConnected` for [`Error::Endpoint`], `BrokenPipe` for
    /// [`Error::Closed`], `InvalidData` for a record that is no Host, and `Other` for [`Error::Panicked`] and
    /// [`Error::Mdns`].
    fn from(error: Error) -> Self {
        let kind = match &error {
            Error::InvalidInput { .. } | Error::Hostname(_) | Error::ServiceInstanceName(_) => {
                io::ErrorKind::InvalidInput
            }
            Error::Socket(e) | Error::Thread(e) => e.kind(),
            Error::Endpoint(_) => io::ErrorKind::NotConnected,
            Error::Closed => io::ErrorKind::BrokenPipe,
            Error::Discovery(_) | Error::NoAddress => io::ErrorKind::InvalidData,
            Error::Panicked | Error::Mdns(_) => io::ErrorKind::Other,
        };
        Self::new(kind, error)
    }
}

#[cfg(test)]
mod tests;
