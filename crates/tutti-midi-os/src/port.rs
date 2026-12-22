//! The ports the operating system lists: [`Port`], its [`PortId`] and [`PortDirection`].

use core::fmt;

use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;

use crate::{EndpointInfo, OsPortIdentity};

/// The operating system's id of one MIDI port while it is connected.
///
/// An id is opaque and lasts while the program runs: do not interpret it or keep it for a later start. It
/// names the same port from the [`Event::Present`](crate::Event::Present) that reported it until
/// the [`Event::Gone`](crate::Event::Gone) that does. If the system gives the id to another device
/// afterwards (ALSA reuses client numbers), the port is reported `Gone` and then `Present`, so an
/// id never names another device without a report. [`Port::identity`] is what survives a restart.
///
/// `PortId` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::PortId;
///
/// let id = PortId::from(7);
/// assert_eq!(u64::from(id), 7);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortId(u64);

/// The id's number, as it is printed in an error.
impl fmt::Display for PortId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl From<u64> for PortId {
    /// An id from a backend's own identifier: ALSA's `Address`, Core MIDI's
    /// `MIDIUniqueID`, or a number this crate minted.
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

impl From<PortId> for u64 {
    /// The backend's identifier. Meaningful only to the backend that made it.
    fn from(id: PortId) -> Self {
        id.0
    }
}

impl From<&Port> for PortId {
    fn from(port: &Port) -> Self {
        port.id
    }
}

/// Which way MIDI flows through a port, from the host's side: `Input` is a port the host reads
/// from, `Output` one it writes to.
///
/// A Function Block's [`Direction`](tutti_ump::function_block::Direction) names the same flow from
/// the device's side, so a port the host reads from belongs to a block that transmits.
///
/// `PortDirection` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::PortDirection;
///
/// assert!(PortDirection::Bidirectional.is_input() && PortDirection::Bidirectional.is_output());
/// assert!(!PortDirection::Input.is_output());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PortDirection {
    /// It sends MIDI to this host.
    Input,
    /// This host sends MIDI to it.
    Output,
    /// Both: one port carries each way.
    Bidirectional,
}

/// `input`, `output` or `input and output`.
impl fmt::Display for PortDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Bidirectional => "input and output",
        })
    }
}

impl PortDirection {
    /// Whether the host can receive from it.
    #[must_use]
    pub const fn is_input(self) -> bool {
        matches!(self, Self::Input | Self::Bidirectional)
    }

    /// Whether the host can send to it.
    #[must_use]
    pub const fn is_output(self) -> bool {
        matches!(self, Self::Output | Self::Bidirectional)
    }
}

/// One MIDI port the operating system offers.
///
/// [`Client::ports`](crate::Client::ports) lists them and [`Event::Present`](crate::Event::Present)
/// reports each one that appears or changes. `Port` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// # fn main() -> Result<(), tutti_midi_os::Error> {
/// let client = tutti_midi_os::Client::open()?;
/// for port in client.ports() {
///     println!("{} ({:?}, {:?})", port.name, port.direction, port.protocol);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Port {
    /// The port's id, which [`Client::open_input`](crate::Client::open_input) and
    /// [`Client::open_output`](crate::Client::open_output) take.
    pub id: PortId,
    /// The port's identity, which survives a restart.
    pub identity: OsPortIdentity,
    /// The name to show, as the operating system reports it.
    pub name: String,
    /// Which way MIDI flows.
    pub direction: PortDirection,
    /// The protocols the port's UMP Endpoint supports, as the operating system reports them
    /// (Endpoint Info Notification, M2-104 section 7.1.2). `None` where it reports none.
    pub protocols: Option<Protocols>,
    /// The protocol in use, as the operating system reports it (Stream Configuration Notification,
    /// M2-104 section 7.1.6). `None` means none is agreed yet, as on Windows MIDI Services before
    /// negotiation: the specification gives no default, and no backend makes one up.
    ///
    /// A port in a Protocol takes and delivers the message types it uses (M2-104 sections 3.2 and
    /// 3.3.1): MIDI 1.0 every type but 0x4, MIDI 2.0 every type but 0x2.
    /// [`Output::send`](crate::Output::send) refuses others, and an input counts one it receives
    /// as lost. With `None` nothing is refused or dropped.
    pub protocol: Option<Protocol>,
    /// What the operating system reports of the port's UMP Endpoint, as it reported it. `None` for
    /// a port that has no Endpoint record.
    pub endpoint: Option<EndpointInfo>,
}

impl Port {
    /// A port that reports no [`protocols`](Self::protocols), no [`protocol`](Self::protocol) and no
    /// [`endpoint`](Self::endpoint) record.
    ///
    /// Only a backend makes a `Port`. `identity` is what survives a restart (for a backend
    /// outside this crate, [`OsPortIdentity::Other`]). Add what the system reports with
    /// [`with_protocols`](Self::with_protocols), [`with_protocol`](Self::with_protocol) and
    /// [`with_endpoint`](Self::with_endpoint); leave out what it does not report, rather than
    /// guess.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::tutti_ump::discovery::Protocols;
    /// use tutti_midi_os::tutti_ump::stream::Protocol;
    /// use tutti_midi_os::{OsPortIdentity, Port, PortDirection, PortId};
    ///
    /// let port = Port::new(
    ///     PortId::from(1),
    ///     OsPortIdentity::Other("my-synth".into()),
    ///     "My Synth",
    ///     PortDirection::Output,
    /// )
    /// .with_protocols(Protocols::Midi1)
    /// .with_protocol(Protocol::Midi1);
    /// assert_eq!(port.name, "My Synth");
    /// assert!(port.endpoint.is_none());
    /// ```
    #[must_use]
    pub fn new(
        id: PortId,
        identity: OsPortIdentity,
        name: impl Into<String>,
        direction: PortDirection,
    ) -> Self {
        Self {
            id,
            identity,
            name: name.into(),
            direction,
            protocols: None,
            protocol: None,
            endpoint: None,
        }
    }

    /// Sets [`protocols`](Self::protocols).
    #[must_use]
    pub fn with_protocols(mut self, protocols: Protocols) -> Self {
        self.protocols = Some(protocols);
        self
    }

    /// Sets [`protocol`](Self::protocol).
    #[must_use]
    pub fn with_protocol(mut self, protocol: Protocol) -> Self {
        self.protocol = Some(protocol);
        self
    }

    /// Sets [`endpoint`](Self::endpoint).
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: EndpointInfo) -> Self {
        self.endpoint = Some(endpoint);
        self
    }
}

#[cfg(test)]
mod tests;
