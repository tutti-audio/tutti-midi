//! The ports the operating system lists: [`Port`], its [`PortHandle`] and [`PortDirection`].

use tutti_ump::stream::Protocol;

use crate::{EndpointInfo, OsPortIdentity};

/// The operating system's handle to one MIDI port while it is connected.
///
/// A handle is opaque and good for one run: do not interpret it or keep it between runs. It
/// names the same port from the [`Event::Present`](crate::Event::Present) that reported it until
/// the [`Event::Gone`](crate::Event::Gone) that does. A port the system gives to another device
/// afterwards (ALSA reuses client numbers) is reported `Gone` and then `Present`, so a handle
/// never silently names another device. [`Port::identity`] is what survives a restart.
///
/// `PortHandle` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::PortHandle;
///
/// let handle = PortHandle::from(7);
/// assert_eq!(u64::from(handle), 7);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortHandle(u64);

impl From<u64> for PortHandle {
    /// A handle from a backend's own identifier: ALSA's `Address`, Core MIDI's
    /// `MIDIUniqueID`, or a number this crate minted.
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

impl From<PortHandle> for u64 {
    /// The backend's identifier. Meaningful only to the backend that made it.
    fn from(handle: PortHandle) -> Self {
        handle.0
    }
}

impl From<&Port> for PortHandle {
    fn from(port: &Port) -> Self {
        port.handle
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
///     println!("{} ({:?}, {})", port.name, port.direction, port.protocol);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Port {
    /// What to give [`Client::open_input`](crate::Client::open_input) and
    /// [`Client::open_output`](crate::Client::open_output).
    pub handle: PortHandle,
    /// What survives a restart.
    pub identity: OsPortIdentity,
    /// The name to show, as the operating system reports it.
    pub name: String,
    /// Which way MIDI flows.
    pub direction: PortDirection,
    /// The protocol the port is in. `Midi2` only if the operating system says MIDI 2.0 is in use
    /// on it; otherwise `Midi1`, never a claim of MIDI 2.0 on no evidence.
    pub protocol: Protocol,
    /// What the operating system reports of the port's UMP Endpoint, unchecked. `None` for a
    /// MIDI 1.0 port that has no Endpoint record.
    pub endpoint: Option<EndpointInfo>,
}

#[cfg(test)]
mod tests;
