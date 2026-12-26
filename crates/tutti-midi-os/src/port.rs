//! The ports the operating system lists: [`Port`], its [`PortId`] and [`PortDirection`].

use core::fmt;

use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;

use tutti_ump::discovery::EndpointReport;

use crate::OsPortIdentity;

/// The number that names a MIDI port while it is connected.
///
/// An id is opaque and lasts only while your program runs: do not interpret it or save it. To
/// find the same device after a restart, save [`Port::identity`].
///
/// It names the same port from the [`Event::Present`](crate::Event::Present) that reported it to
/// the [`Event::Gone`](crate::Event::Gone). If the system later gives the number to another device
/// (ALSA reuses client numbers), you see `Gone` and then `Present`. An id never changes device
/// without telling you.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::PortId;
///
/// let id = PortId::from(7);
/// assert_eq!(u64::from(id), 7);
/// assert_eq!(id.to_string(), "7");
/// ```
///
/// `PortId` is `Send` and `Sync`.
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

/// Which way MIDI flows through a port, seen from your program.
///
/// `Input` is a port you read from, such as a keyboard. `Output` is a port you send to, such as a
/// synthesizer.
///
/// A MIDI 2.0 Function Block's [`Direction`](tutti_ump::function_block::Direction) is seen from the
/// device's side instead, so a port you read from belongs to a block that transmits.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::PortDirection;
///
/// assert!(PortDirection::Bidirectional.is_input() && PortDirection::Bidirectional.is_output());
/// assert!(!PortDirection::Input.is_output());
/// ```
///
/// `PortDirection` is `Send` and `Sync`.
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
    /// Returns `true` if you can receive from the port.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub const fn is_input(self) -> bool {
        matches!(self, Self::Input | Self::Bidirectional)
    }

    /// Returns `true` if you can send to the port.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub const fn is_output(self) -> bool {
        matches!(self, Self::Output | Self::Bidirectional)
    }
}

/// One MIDI port of the computer: a keyboard, a synthesizer, another program.
///
/// [`Client::ports`](crate::Client::ports) lists the ports, and
/// [`Event::Present`](crate::Event::Present) reports each one that appears or changes.
///
/// # Examples
///
/// Print what is connected:
///
/// ```no_run
/// # fn demo(client: &tutti_midi_os::Client) {
/// for port in client.ports() {
///     println!("{} ({}, {:?})", port.name, port.direction, port.protocol);
/// }
/// # }
/// ```
///
/// `Port` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Port {
    /// The number to give to [`Client::open_input`](crate::Client::open_input) or
    /// [`Client::open_output`](crate::Client::open_output).
    pub id: PortId,
    /// What names the device after a restart.
    pub identity: OsPortIdentity,
    /// The name to show to a person, as the system reports it.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux the name is built from the application's or device's client name and the port name.
    pub name: String,
    /// Whether you can read from it, send to it, or both.
    ///
    /// # Platform-specific behavior
    ///
    /// A Windows MIDI Services port is always `Bidirectional`, and a Linux port can be. On macOS,
    /// WinMM and in a browser a port is `Input` or `Output`.
    pub direction: PortDirection,
    /// The protocols the device supports, or `None` if the system does not say.
    ///
    /// This is its Endpoint Info Notification (M2-104 section 7.1.2).
    ///
    /// # Platform-specific behavior
    ///
    /// WinMM and web browsers carry only MIDI 1.0, so they report `Midi1`. Linux and macOS may
    /// report `None`.
    pub protocols: Option<Protocols>,
    /// The protocol in use, MIDI 1.0 or MIDI 2.0, or `None` if none is agreed yet.
    ///
    /// The specification gives no default and no backend invents one. The value is from the Stream
    /// Configuration Notification (M2-104 section 7.1.6).
    ///
    /// A port refuses the other version's channel messages; see
    /// [what a port takes](crate::Output#what-a-port-takes). With `None` it refuses nothing.
    ///
    /// # Platform-specific behavior
    ///
    /// Windows MIDI Services reports `None` before the two sides negotiate. Linux always says
    /// one: the protocol the kernel delivers to the port.
    ///
    /// WinMM and web browsers always report `Midi1`.
    pub protocol: Option<Protocol>,
    /// What the system reports about the MIDI 2.0 device behind the port, its *UMP Endpoint*
    /// (M2-104 section 7.1), with its Function Blocks.
    ///
    /// The values are copied as the system gave them, including ones the specification reserves.
    /// This crate does not check them, so your application decides what to believe. A field the
    /// system cannot report is `None` or empty: Core MIDI gives no UMP version.
    ///
    /// `None` for a port with no such record.
    ///
    /// # Platform-specific behavior
    ///
    /// Linux, macOS and Windows MIDI Services can report it. WinMM and web browsers never do.
    pub endpoint: Option<EndpointReport>,
}

impl Port {
    /// Creates a port with no protocols, protocol or endpoint record.
    ///
    /// Only a [`custom`](crate::custom) backend needs this. Give an `identity` that survives a
    /// restart ([`OsPortIdentity::Other`]), and add what your system reports with
    /// [`with_protocols`](Self::with_protocols), [`with_protocol`](Self::with_protocol) and
    /// [`with_endpoint`](Self::with_endpoint). Leave out what it does not report rather than guess.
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
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub fn with_protocols(mut self, protocols: Protocols) -> Self {
        self.protocols = Some(protocols);
        self
    }

    /// Sets [`protocol`](Self::protocol).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub fn with_protocol(mut self, protocol: Protocol) -> Self {
        self.protocol = Some(protocol);
        self
    }

    /// Sets [`endpoint`](Self::endpoint).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new), which adds the protocols the same way.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: EndpointReport) -> Self {
        self.endpoint = Some(endpoint);
        self
    }
}

#[cfg(test)]
mod tests;

/// The protocol to ask the operating system to carry a port in, for a port whose protocol is
/// `protocol`: that one, and MIDI 2.0 where none is agreed or the system says none. On Linux
/// every listed port has one (`backend/alsa/listing.rs`), so the default is Core MIDI's.
///
/// M2-104 names no default (section 7.1.6: a Stream Configuration Request selects it), and of the
/// two only asking for MIDI 2.0 loses nothing: translating MIDI 1.0 up keeps every value, and
/// translating MIDI 2.0 down drops resolution and messages (M2-104 Appendix D). It is safe towards
/// a receiver that speaks MIDI 1.0 because Core MIDI translates to the protocol of the connection
/// that receives: an input port's (`MIDIInputPortCreateWithProtocol`) and a destination's
/// (`MIDIDestinationCreateWithProtocol`), "the system will automatically convert to this protocol
/// as needed" (`MIDIServices.h`). ALSA translates too, but not to the specification up to at
/// least Linux 7.4 (see [`Client::publish`](crate::Client::publish)), so an output there is opened
/// in the destination's protocol and the kernel translates nothing for it.
#[cfg(any(alsa_backend, target_os = "macos", test))]
pub(crate) fn protocol_to_ask(protocol: Option<Protocol>) -> Protocol {
    protocol.unwrap_or(Protocol::Midi2)
}
