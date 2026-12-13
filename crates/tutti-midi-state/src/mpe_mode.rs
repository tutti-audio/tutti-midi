use tutti_midi_mpe::Mpe11Zones;
use tutti_ump::MidiChannel;

/// How a receiver treats MPE: the three states a session chooses between.
///
/// M1-100's MPE Mode is [`Mpe11Zones`] when it is on; Single Channel Rotation (M2-104
/// Appendix C.3) is a session policy over one channel, so the choice among the three is this
/// crate's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MpeMode {
    /// Every channel is its own: MPE is off.
    #[default]
    Disabled,
    /// The MPE zones of M1-100 are configured.
    Zones(Mpe11Zones),
    /// Notes rotate over one `channel` (M2-104 Appendix C.3).
    SingleChannelRotation {
        /// The channel the rotation uses.
        channel: MidiChannel,
    },
}
