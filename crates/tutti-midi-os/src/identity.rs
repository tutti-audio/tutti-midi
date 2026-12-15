//! What names a port in a way that survives a restart: [`OsPortIdentity`] and [`WinMmPort`].

use core::fmt;

use tutti_ump::stream::ProductInstanceId;

/// How the operating system names a MIDI port in a way that survives a restart.
///
/// Which variant a [`Port`](crate::Port) carries depends on the backend: ALSA client and port
/// names, Core MIDI's unique id, a Windows MIDI Services endpoint id, a WinMM port with its
/// direction, a Web MIDI port's id or, for a backend outside this crate, [`Other`](Self::Other).
/// [`Product`](Self::Product) is never made by this crate: it is what an application builds from
/// [`EndpointInfo::product_instance_id`](crate::EndpointInfo::product_instance_id) when the
/// device reports one.
///
/// With the `serde` feature the identity is written by variant name, so renaming a variant
/// breaks saved files.
///
/// `OsPortIdentity` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::OsPortIdentity;
///
/// let identity = OsPortIdentity::alsa("Keystep", "Keystep MIDI 1");
/// // ALSA names only: another unit of the same name has the same identity.
/// assert!(!identity.names_a_unit());
/// assert_eq!(identity, OsPortIdentity::alsa("Keystep", "Keystep MIDI 1"));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum OsPortIdentity {
    /// The UMP Product Instance Id (M2-104 section 7.1.5): the device's own, the same across
    /// restarts and across ports.
    Product(ProductInstanceId),
    /// Core MIDI's `MIDIUniqueID`, persistent across restarts.
    CoreMidi(i32),
    /// ALSA names only: a client number is a handle to the current connection, so the client
    /// and port name stand in.
    Alsa {
        /// The sequencer client's name.
        client: String,
        /// The port's name.
        port: String,
    },
    /// A Windows Multimedia (WinMM) input port. The direction is part of the identity because
    /// an input and an output of one unit share what names the device.
    WinMmInput(WinMmPort),
    /// A Windows Multimedia (WinMM) output port; see [`WinMmInput`](Self::WinMmInput).
    WinMmOutput(WinMmPort),
    /// A Windows MIDI Services endpoint, by the service's endpoint device id: the device
    /// interface path, which survives a replug. One id names both directions of the endpoint.
    MidiServices(String),
    /// A Web MIDI port, by its `MIDIPort.id`: the browser's own identifier of the port, kept
    /// across sessions where the browser can (W3C Web MIDI API, `MIDIPort`, `id`). An input and
    /// an output have different ids.
    WebMidi(String),
    /// A port of a backend outside this crate , by an identifier
    /// the backend gives: it must name one unit of the device and survive a restart, as the
    /// identifiers of the variants above do.
    Other(String),
}

impl OsPortIdentity {
    /// An ALSA port, known by its client and port name.
    #[must_use]
    pub fn alsa(client: impl Into<String>, port: impl Into<String>) -> Self {
        Self::Alsa {
            client: client.into(),
            port: port.into(),
        }
    }

    /// A WinMM input port.
    #[must_use]
    pub fn winmm_input(port: WinMmPort) -> Self {
        Self::WinMmInput(port)
    }

    /// A WinMM output port.
    #[must_use]
    pub fn winmm_output(port: WinMmPort) -> Self {
        Self::WinMmOutput(port)
    }

    /// Whether the identity names one unit across a replug: every identity but a bare name
    /// (ALSA's client and port, a WinMM port with no interface path), which another unit of the
    /// same name shares.
    #[must_use]
    pub fn names_a_unit(&self) -> bool {
        match self {
            Self::Product(_)
            | Self::CoreMidi(_)
            | Self::MidiServices(_)
            | Self::WebMidi(_)
            | Self::Other(_)
            | Self::WinMmInput(WinMmPort::Interface(_))
            | Self::WinMmOutput(WinMmPort::Interface(_)) => true,
            Self::Alsa { .. }
            | Self::WinMmInput(WinMmPort::Named { .. })
            | Self::WinMmOutput(WinMmPort::Named { .. }) => false,
        }
    }
}

/// What names a WinMM port: the best the driver gives.
///
/// WinMM numbers ports by position in a list that shifts when a device comes or goes. A driver
/// that reports a device interface path gives a name that survives a replug; one that does not
/// leaves the product name (cut to 31 characters) and the driver's ids.
///
/// `WinMmPort` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::WinMmPort;
///
/// let port = WinMmPort::Named { name: "USB MIDI".into(), manufacturer: 0x41, product: 0x12 };
/// assert_eq!(port.to_string(), "USB MIDI/0041:0012");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WinMmPort {
    /// The device interface path the driver reports.
    Interface(String),
    /// The product name and ids, for a driver that reports no path.
    Named {
        /// The product name the driver reports.
        name: String,
        /// The manufacturer id the driver reports.
        manufacturer: u16,
        /// The product id the driver reports.
        product: u16,
    },
}

impl fmt::Display for WinMmPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Interface(path) => f.write_str(path),
            Self::Named {
                name,
                manufacturer,
                product,
            } => write!(f, "{name}/{manufacturer:04x}:{product:04x}"),
        }
    }
}

impl fmt::Display for OsPortIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Product(id) => write!(f, "product:{id}"),
            Self::CoreMidi(id) => write!(f, "coremidi:{id}"),
            Self::Alsa { client, port } => write!(f, "alsa:{client}/{port}"),
            Self::WinMmInput(port) => write!(f, "winmm-in:{port}"),
            Self::WinMmOutput(port) => write!(f, "winmm-out:{port}"),
            Self::MidiServices(id) => write!(f, "midi-services:{id}"),
            Self::WebMidi(id) => write!(f, "web-midi:{id}"),
            Self::Other(id) => write!(f, "other:{id}"),
        }
    }
}

#[cfg(test)]
mod tests;
