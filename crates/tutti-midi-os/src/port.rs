//! The ports the operating system lists: [`Port`], its [`PortId`] and [`PortDirection`].

use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;

use crate::{EndpointInfo, OsPortIdentity};

/// The operating system's id of one MIDI port while it is connected.
///
/// An id is opaque and good for one run: do not interpret it or keep it between runs. It
/// names the same port from the [`Event::Present`](crate::Event::Present) that reported it until
/// the [`Event::Gone`](crate::Event::Gone) that does. A port the system gives to another device
/// afterwards (ALSA reuses client numbers) is reported `Gone` and then `Present`, so an id
/// never silently names another device. [`Port::identity`] is what survives a restart.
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
/// A Function Block's [`Direction`](tutti_ump::function_block::Direction) is the same flow
/// from the device's side, so the two are opposite words for one fact: a port the host reads
/// from belongs to a block that transmits.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PortDirection {
    /// It sends MIDI to this host.
    Input,
    /// This host sends MIDI to it.
    Output,
    /// Both: one port carries each way.
    Bidirectional,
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
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Port {
    /// What to give [`Client::open_input`](crate::Client::open_input) and
    /// [`Client::open_output`](crate::Client::open_output).
    pub id: PortId,
    /// What survives a restart.
    pub identity: OsPortIdentity,
    /// The name to show, as the operating system reports it.
    pub name: String,
    /// Which way MIDI flows.
    pub direction: PortDirection,
    /// The protocols the port's UMP Endpoint supports, as the operating system reports them
    /// (Endpoint Info Notification, M2-104 section 7.1.2). `None` where it reports none.
    pub protocols: Option<Protocols>,
    /// The protocol in use, as the operating system reports it (Stream Configuration Notification,
    /// M2-104 section 7.1.6). `None` is a protocol not agreed yet, as on Windows MIDI Services
    /// before negotiation: the specification gives no default, and no backend makes one up.
    ///
    /// A MIDI 1.0 port (`Some(Protocol::Midi1)`) takes and delivers packets with a MIDI 1.0 form
    /// only: [`Output::send`](crate::Output::send) refuses others, and an input counts one it
    /// receives lost. With `None` nothing is refused or dropped.
    pub protocol: Option<Protocol>,
    /// What the operating system reports of the port's UMP Endpoint, unchecked. `None` for a
    /// MIDI 1.0 port that has no Endpoint record.
    pub endpoint: Option<EndpointInfo>,
}

impl Port {
    /// A port with no [`endpoint`](Self::endpoint) record.
    ///
    /// Only a backend makes a `Port`. `identity` is what survives a restart (for a backend
    /// outside this crate, [`OsPortIdentity::Other`]); `protocols` and `protocol` are what the system
    /// reports, and `None` where it reports nothing (never a guess). Set `endpoint` on the result
    /// where the system reports one.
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
    ///     Some(Protocols::Midi1),
    ///     Some(Protocol::Midi1),
    /// );
    /// assert_eq!(port.name, "My Synth");
    /// assert!(port.endpoint.is_none());
    /// ```
    #[must_use]
    pub fn new(
        id: PortId,
        identity: OsPortIdentity,
        name: &str,
        direction: PortDirection,
        protocols: Option<Protocols>,
        protocol: Option<Protocol>,
    ) -> Self {
        Self {
            id,
            identity,
            name: name.to_owned(),
            direction,
            protocols,
            protocol,
            endpoint: None,
        }
    }
}

#[cfg(test)]
mod tests;
