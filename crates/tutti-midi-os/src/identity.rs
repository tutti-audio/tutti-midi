//! What names a port in a way that survives a restart: [`OsPortIdentity`] and [`WinMmPort`].

use core::fmt;

/// What names a MIDI port after a restart, as the operating system knows it.
///
/// Save this to reopen the device the user picked last time. A [`PortId`](crate::PortId) will not
/// do, because it lasts only while the program runs. Which variant a [`Port`](crate::Port) has
/// depends on the backend.
///
/// How sure the match is depends on the variant. A device that reports a serial number gives a
/// better one,
/// [`EndpointReport::product_instance_id`](tutti_ump::discovery::EndpointReport::product_instance_id),
/// and you may build your own identity from it.
///
/// With the `serde` feature the identity is written by variant name, so a saved file stops reading
/// if a variant is renamed.
///
/// # Platform-specific behavior
///
/// Linux has only names, so two identical devices can be told apart only by their order. macOS has
/// a unique number, and Windows MIDI Services and web browsers an id string. WinMM has the
/// device's interface path, or its name and product numbers.
///
/// # Examples
///
/// On Linux only the names are known:
///
/// ```
/// use tutti_midi_os::OsPortIdentity;
///
/// let identity = OsPortIdentity::alsa("Keystep", "Keystep MIDI 1");
/// // A second unit of the same model has the same identity.
/// assert_eq!(identity, OsPortIdentity::alsa("Keystep", "Keystep MIDI 1"));
/// assert_eq!(identity.to_string(), "alsa:Keystep/Keystep MIDI 1");
/// ```
///
/// `OsPortIdentity` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum OsPortIdentity {
    /// macOS: Core MIDI's `MIDIUniqueID`, which stays the same across restarts.
    CoreMidi(i32),
    /// Linux: the client and port names.
    ///
    /// ALSA's numbers last only as long as the connection, so the names stand in. Another unit of
    /// the same name has the same identity.
    Alsa {
        /// The sequencer client's name.
        client: String,
        /// The port's name.
        port: String,
    },
    /// Windows Multimedia (WinMM): an input port.
    ///
    /// The direction is part of the identity because the input and the output of one device share
    /// the rest.
    WinMmInput(WinMmPort),
    /// Windows Multimedia (WinMM): an output port; see [`WinMmInput`](Self::WinMmInput).
    WinMmOutput(WinMmPort),
    /// Windows MIDI Services: the endpoint device id.
    ///
    /// It is the device interface path, which survives unplugging and plugging in again. One id
    /// names both directions.
    MidiServices(String),
    /// Web browsers: the port's `MIDIPort.id`.
    ///
    /// The browser keeps it across sessions where it can (W3C Web MIDI API, `MIDIPort`, `id`). An
    /// input and an output have different ids.
    WebMidi(String),
    /// A port of a [`custom`](crate::custom) backend.
    ///
    /// The identifier must name one unit of the device and stay the same across restarts.
    Other(String),
    /// A port that the program itself publishes, by its name.
    ///
    /// No system lists a program its own ports. `tutti-midi-connection` gives this identity to
    /// those it publishes, so that a saved config finds the port of the same name again.
    Published(String),
}

impl OsPortIdentity {
    /// Creates the identity of an ALSA port from its client and port names.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    #[must_use]
    pub fn alsa(client: impl Into<String>, port: impl Into<String>) -> Self {
        Self::Alsa {
            client: client.into(),
            port: port.into(),
        }
    }

    /// Creates the identity of a WinMM input port.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::{OsPortIdentity, WinMmPort};
    ///
    /// let port = WinMmPort::Named { name: "USB MIDI".into(), manufacturer: 0x41, product: 0x12 };
    /// assert_eq!(OsPortIdentity::winmm_input(port).to_string(), "winmm-in:USB MIDI/0041:0012");
    /// ```
    #[must_use]
    pub fn winmm_input(port: WinMmPort) -> Self {
        Self::WinMmInput(port)
    }

    /// Creates the identity of a WinMM output port.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::{OsPortIdentity, WinMmPort};
    ///
    /// let port = WinMmPort::Named { name: "USB MIDI".into(), manufacturer: 0x41, product: 0x12 };
    /// assert_eq!(OsPortIdentity::winmm_output(port).to_string(), "winmm-out:USB MIDI/0041:0012");
    /// ```
    #[must_use]
    pub fn winmm_output(port: WinMmPort) -> Self {
        Self::WinMmOutput(port)
    }
}

/// What Windows Multimedia (WinMM) knows about a port.
///
/// WinMM numbers ports by their place in a list, which shifts when a device comes or goes. A driver
/// that reports a device interface path gives a name that survives unplugging. One that does not
/// leaves the product name (cut to 31 characters) and its ids.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::WinMmPort;
///
/// let port = WinMmPort::Named { name: "USB MIDI".into(), manufacturer: 0x41, product: 0x12 };
/// assert_eq!(port.to_string(), "USB MIDI/0041:0012");
/// ```
///
/// `WinMmPort` is `Send` and `Sync`.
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
            Self::CoreMidi(id) => write!(f, "coremidi:{id}"),
            Self::Alsa { client, port } => write!(f, "alsa:{client}/{port}"),
            Self::WinMmInput(port) => write!(f, "winmm-in:{port}"),
            Self::WinMmOutput(port) => write!(f, "winmm-out:{port}"),
            Self::MidiServices(id) => write!(f, "midi-services:{id}"),
            Self::WebMidi(id) => write!(f, "web-midi:{id}"),
            Self::Other(id) => write!(f, "other:{id}"),
            Self::Published(name) => write!(f, "published:{name}"),
        }
    }
}

#[cfg(test)]
mod tests;
