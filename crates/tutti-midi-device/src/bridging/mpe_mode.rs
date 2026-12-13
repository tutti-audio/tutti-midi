use tutti_midi1::MidiChannel;
use tutti_mpe::Mpe11Zones;

/// How a receiver spreads notes over channels for MPE (MIDI Polyphonic Expression), when it does.
///
/// [`Zones`](Self::Zones) follows the MPE zones set up by the MPE Configuration message (M1-100).
/// [`SingleChannelRotation`](Self::SingleChannelRotation) puts every note on one channel and tells
/// notes apart by the note number the sender rotates through, with each note's pitch carried in
/// its own message (M2-104 Appendix C.3). With MPE off there is no `MpeMode`: use
/// `Option<MpeMode>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MpeMode {
    /// The MPE zones of M1-100 are in use.
    Zones(Mpe11Zones),
    /// Notes share one `channel`, each under its own rotating note number (M2-104 Appendix C.3).
    SingleChannelRotation {
        /// The channel the rotation uses.
        channel: MidiChannel,
    },
}
