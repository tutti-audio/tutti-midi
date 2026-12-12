#![doc = include_str!("../README.md")]
//! The individual MIDI-CI Profile specifications over `tutti-midi-ci`, and nothing else: what
//! each Profile defines on top of Profile Configuration (M2-102).
//!
//! [`SuggestedCc`] is the table of the Default Control Change Mapping Profile (M2-113), the
//! functions it suggests for each Control Change. The Default Drum Note Map
//! ([`DrumInstrument`], M2-125), Drawbar Organ ([`Drawbar`], M2-121) and Rotary Speaker
//! ([`RotaryControl`], M2-122) Profiles are the same kind of table, [`Gm2FunctionBlock`] and
//! [`Gm2SingleChannel`] say whether a peer has General MIDI 2 enabled (M2-118, M2-119), and the
//! Note On Orchestral Articulation Profile (M2-123) is [`Articulation`] and its types.
//! [`ProfileDetails`] reads the Profile Details Reply of the Profiles here.
//!
//! The MIDI-CI MPE Profile (M2-120) is [`ProfileZone`], [`ProfileZones`], [`MpeFeatures`] and
//! [`MpeExpression`] over the zone layout of `tutti-midi-mpe`; [`MpeProfileRule`] is the
//! [`ProfileRule`](tutti_midi_ci::ProfileRule) that holds a device's enabled zones to share no
//! Channel (M2-120 §3.4), and [`mpe_zones`] reads the zones a peer's table has enabled.
//!
//! These are values over a Profile Id's table: the Profile Configuration messages and their
//! state machines are `tutti-midi-ci`'s.

#![forbid(unsafe_code)]

mod articulation;
mod curve;
mod default_cc;
mod drawbar;
mod drum_map;
mod gm2;
mod mpe;
mod mpe_rule;
mod profile_details;
mod rotary;
mod two_state;

#[cfg(test)]
mod testing;

pub use articulation::{
    Articulation, ArticulationDetails, ArticulationDetailsError, ArticulationError,
    ArticulationFeatures, Classification, ColorSound, CoreSound, CustomClassification,
    CustomSounds, EffectSound, GestureSound, IntervallicTrill, MuteAmount, MuteError, MuteMessage,
    MuteState, MuteType, MuteTypeError, NoteArticulation, NoteEnding, NoteOffArticulation,
    ORCHESTRAL_MUTE_AMOUNT, ORCHESTRAL_MUTE_TYPE, PlayingPosition, ReleaseTime, RunSound,
    SameNoteSound, ShortSound, Sound, SoundSet, StringAssignment, Stroke, SubclassCounts,
    VariationCount,
};
pub use curve::{send_level, volume_gain};
pub use default_cc::{CcFunction, CcPart, CcReset, CcValue, DefaultCcLevel, SuggestedCc};
pub use drawbar::{
    Drawbar, DrawbarSetting, ORGAN_HIGHEST_NOTE, ORGAN_LOWEST_NOTE, ORGAN_REFERENCE_NOTE,
    OrganFeatures, OrganLevel, OrganOption, OrganValue, VibratoChorus,
};
pub use drum_map::{
    BitmapPosition, DrumControl, DrumFeatures, DrumInstrument, DrumNoteMapLevel,
    MutuallyExclusiveSet,
};
pub use gm2::{Gm2FunctionBlock, Gm2Role, Gm2SingleChannel};
pub use mpe::{
    ControllerSupport, MpeExpression, MpeFeatures, MpeOverlapError, MpeZoneSet, PitchBendSupport,
    ProfileZone, ProfileZoneError, ProfileZones,
};
pub use mpe_rule::{EnabledMpeZones, MpeProfileRule, mpe_zones};
pub use profile_details::ProfileDetails;
pub use rotary::{RotaryControl, RotarySpeaker, RotaryValue};
pub use two_state::{SwitchMeaning, TwoState};
