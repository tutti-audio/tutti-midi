//! The note logic of an instrument, as one pure step.
//!
//! `VoiceAllocator::step(channel, message, patch, level)` reads one channel voice
//! message and the voices that exist, and returns the [`VoiceCommand`]s the
//! instrument must carry out. It renders no audio, owns no voice and allocates
//! nothing after [`VoiceAllocator::new`]. What differs between instruments is a value
//! of [`VoiceConfig`] and a [`Patch`]; the logic below is the same for all of them.
//!
//! The core serves one Group's sixteen channels (M2-104 section 2.1.2: a Group's
//! channels are separate from every other Group's): an instrument that plays
//! one Group reads its messages and gives `step` the channel, so no Group is
//! ever merged into these tables.
//!
//! Reading order: [`VoiceConfig`] (the declared differences), [`VoiceCommand`] (what comes
//! out), then `VoiceAllocator::step`, which is the whole of it.
//!
//! # What the instrument tells the core
//!
//! The voices that exist, as a lookup: `level(id)` is the envelope level of the
//! voice `id` ([`Amplitude`]), or `None` when the instrument no longer has it.
//! The instrument keeps its voices in whatever order and structure it likes;
//! the core asks about its own notes by id and needs no list, no order and no
//! copy. It calls `level` on a note message only (never for a controller, a
//! bend or a pressure): a note whose voice has ended stays in the core's table
//! until then, so a command may name a voice that has since ended. The
//! instrument ignores a command for a voice it no longer has.
//!
//! # Rules of this crate's own
//!
//! MIDI 1.0 does not say what a repeated key, a full pool, or a mono
//! instrument whose key is let go while another is still down should do. The
//! core's answers are named in [`Retrigger`], [`Steal`] and the mono rule below,
//! and are the same for every instrument that does not say otherwise.
//!
//! **Mono and legato play the last note, with a stack of the keys that are down** (the
//! usual last-note priority): releasing the sounding key while others are
//! down returns to the most recent of them (a legato instrument moves its voice
//! there, a mono one restarts), and only when no key is down does a release
//! happen, subject to the pedals. The stack of a channel holds 16
//! keys; past that the oldest is forgotten. A layered note keeps its layers
//! across keys: a prior voice is taken over by the new key's voice with the
//! same [`VoiceSpec::tag`].
//!
//! **Legato and glide follow M1 pp.14 to 17**, per channel: the Legato Footswitch
//! (CC 68) makes the channel [`Mode::Legato`] while it is down; a Portamento
//! Control (CC 84) names the source key of the next Note On on its channel (and
//! only that one), which then glides from it, or, with a voice sounding at the
//! source key (releasing or not), moves that voice with no new attack;
//! Portamento On (CC 65) glides a note from the key struck before it. The
//! [`Glide`] on a [`VoiceCommand::Start`] or [`VoiceCommand::Retarget`] says from which key
//! and for how long (the channel's Portamento Time). What a channel holds
//! besides notes is its [`ControllerState`].

use alloc::vec::Vec;
use core::num::{NonZeroU16, NonZeroUsize};

use tutti_general_midi::{INITIAL_VALUES, master as general_midi_master};
use tutti_general_midi::{pitch_bend_sensitivity, portamento_time};
use tutti_midi_set::Set;
use tutti_midi1::MidiChannel;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::control_change::{ControllerNumber, Stop};
use tutti_midi1::parameter_number::{DataEntry, DataStep, Rpn};
use tutti_ump::controller_state::{Changed, ControllerState, InitialValues};
use tutti_ump::function_block::GroupsSpanned;
use tutti_ump::midi2::{Attribute, BendValue, ChannelVoice, ControlValue, Velocity};
use tutti_ump::{Address, Group, Message, Ump};
use tutti_units::{Amplitude, Bipolar, Losses, Normalized, RoundFrom, Seconds, Semitones};
use tutti_universal_sysex::tuning::{
    Capacity, Changed as Stored, KeyTable, NoSuchTuning, NonRealTime as TuningSetup,
    RealTime as TuningNow, Store,
};
use tutti_universal_sysex::{Addressed, Recipient, Universal, device_control, gm, universal};

use crate::master::MasterGain;
use crate::{Holds, NoteControl, NoteId, Phase};
use tutti_midi1::channel_mode::{self, Receiver};
use tutti_midi1::holds::SostenutoPedal;
use tutti_ump::per_note::{MAX_EVENTS as NOTE_EVENTS, NOTE_CONTROLS, NoteEvent, PerNoteState};
use tutti_universal_sysex::device_control::master::Master;

const CHANNELS: usize = 16;

/// The most voices one note may start. A patch that asks for more is cut short.
const MAX_SPECS: usize = 32;

/// The keys that are down which a mono or legato channel remembers.
const DOWN_KEYS: usize = 16;

/// A voice, named in the order the core started them. Ids only grow and are 64
/// bits wide, so two voices never share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoiceId(u64);

impl VoiceId {
    /// The voice numbered `id`. Every `u64` names a voice, so this is total.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl From<VoiceId> for u64 {
    fn from(id: VoiceId) -> Self {
        id.get()
    }
}

/// The instrument's answer to "does this voice still sound, and how loud":
/// its envelope level, `None` for a voice it no longer has.
type Levels<'a> = &'a dyn Fn(VoiceId) -> Option<Amplitude>;

/// How many voices sound for a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Any number, up to the polyphony.
    Poly,
    /// One note for each channel: a new key takes over the voices the channel
    /// has, with a new attack. M1 p.22 asks a Mono channel to play legato; this
    /// is for an instrument that chooses to retrigger.
    Mono,
    /// One note for each channel: a new key while one is down moves the voices
    /// to the new key without a new attack.
    Legato,
}

/// What a key struck again does while an earlier strike of it sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Retrigger {
    /// Releases the earlier strike's voices at once, whatever holds them.
    Replace,
    /// Leaves them sounding. Each Note Off then ends one strike, the oldest
    /// first.
    Layer,
}

/// How a voice is chosen to give way when every slot is taken. A voice already
/// released always goes before any one still kept open; among released voices the quietest
/// goes first. A strike never takes a voice it started itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Order {
    /// The one started longest ago.
    Oldest,
    /// The one started last.
    Newest,
    /// The one with the lowest envelope level.
    Quietest,
    /// The highest key.
    HighestNote,
    /// The lowest key.
    LowestNote,
}

/// What happens to a note when no slot is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steal {
    /// The note is dropped; nothing sounding is disturbed.
    Never,
    /// A sounding voice gives way, by [`Order`].
    By(Order),
}

/// The declared differences between instruments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceConfig {
    /// Poly, mono or legato: each channel's mode until a Mono or Poly Mode On
    /// (CC 126, 127) moves it. A channel a Mono Mode On made monophonic plays
    /// legato, unless this is [`Mode::Mono`].
    pub mode: Mode,
    /// A key struck again.
    pub retrigger: Retrigger,
    /// The most voices sounding at once.
    pub polyphony: NonZeroUsize,
    /// Who gives way when that is reached.
    pub steal: Steal,
    /// Whether a voice with a group number ends the others of its group and
    /// scope (see [`VoiceSpec`]).
    pub exclusive_groups: bool,
    /// Whether CC 66 holds the notes sounding when it goes down.
    pub sostenuto: bool,
    /// Whether the damper pressed after a Note Off takes the releasing voice
    /// again (GM2 section 3.3.7: pianos and related timbres). Off by default;
    /// a Rhythm Channel ignoring the damper never does.
    pub redamper: bool,
    /// What a full pitch bend spans on a channel until RPN 0 says otherwise.
    pub bend_range: Semitones,
    /// What a full Per-Note Pitch Bend spans on a channel until RPN 0/7 says
    /// otherwise (M2-104 section 7.4.13 gives no default).
    pub per_note_bend_range: Semitones,
    /// The Rhythm Channels (GM2 section 2.4), which the instrument marks: each
    /// key is a different sound there. On one:
    ///
    /// - a Note Off is ignored, but for the keys
    ///   [`Patch::rhythm_note_ends_at_note_off`] names (section 2.8.1);
    /// - the channel stays polyphonic (Mode 4 is for Melody Channels, section
    ///   2.5);
    /// - no key or master tuning moves a note (CA-025 asks that the message not
    ///   shift MIDI notes for key-based instruments; GM2 sections 4.2, 4.3 and
    ///   4.7);
    /// - with [`recommended_ignores`](Self::recommended_ignores), more.
    pub rhythm_channels: Set<MidiChannel>,
    /// Whether Rhythm Channels also ignore what GM2 recommends they not respond
    /// to: the damper, Portamento On/Off, Sostenuto, Modulation Depth, Pitch
    /// Bend and Channel Pressure, and RPN 0, 1, 2 and 5 (sections 3.3, 3.4,
    /// 3.6 and 3.7). On by default.
    pub recommended_ignores: bool,
    /// How many tuning banks and programs the core holds for the MIDI Tuning
    /// Standard.
    pub tuning: Capacity,
}

impl VoiceConfig {
    /// The polyphony of [`VoiceConfig::default`], [`mono`](Self::mono) and
    /// [`legato`](Self::legato): enough for a monophonic note's layers.
    pub const DEFAULT_POLYPHONY: NonZeroUsize = NonZeroUsize::new(8).unwrap();

    /// A polyphonic instrument of `polyphony` voices: a struck key again
    /// replaces its voice ([`Retrigger::Replace`]), the oldest voice gives way
    /// when the pool is full, there are no exclusive groups, CC 66 is the
    /// sostenuto, and a full bend spans General MIDI's 2 semitones (a per-note
    /// one 48).
    #[must_use]
    pub const fn poly(polyphony: NonZeroUsize) -> Self {
        Self {
            mode: Mode::Poly,
            retrigger: Retrigger::Replace,
            polyphony,
            steal: Steal::By(Order::Oldest),
            exclusive_groups: false,
            sostenuto: true,
            redamper: false,
            bend_range: Semitones::new(2.0),
            per_note_bend_range: Semitones::new(48.0),
            rhythm_channels: Set::EMPTY,
            recommended_ignores: true,
            tuning: Capacity::DEFAULT,
        }
    }

    /// [`poly`](Self::poly) in [`Mode::Mono`], with
    /// [`DEFAULT_POLYPHONY`](Self::DEFAULT_POLYPHONY) for a monophonic note's
    /// layers.
    #[must_use]
    pub const fn mono() -> Self {
        Self::poly(Self::DEFAULT_POLYPHONY).with_mode(Mode::Mono)
    }

    /// [`poly`](Self::poly) in [`Mode::Legato`], with
    /// [`DEFAULT_POLYPHONY`](Self::DEFAULT_POLYPHONY).
    #[must_use]
    pub const fn legato() -> Self {
        Self::poly(Self::DEFAULT_POLYPHONY).with_mode(Mode::Legato)
    }

    /// These rules with `mode`.
    #[must_use]
    pub const fn with_mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// These rules with `retrigger`.
    #[must_use]
    pub const fn with_retrigger(mut self, retrigger: Retrigger) -> Self {
        self.retrigger = retrigger;
        self
    }

    /// These rules with `polyphony` voices.
    #[must_use]
    pub const fn with_polyphony(mut self, polyphony: NonZeroUsize) -> Self {
        self.polyphony = polyphony;
        self
    }

    /// These rules with `steal`.
    #[must_use]
    pub const fn with_steal(mut self, steal: Steal) -> Self {
        self.steal = steal;
        self
    }

    /// These rules with exclusive groups on or off.
    #[must_use]
    pub const fn with_exclusive_groups(mut self, on: bool) -> Self {
        self.exclusive_groups = on;
        self
    }

    /// These rules with re-damper, or not: the damper pressed after a Note Off
    /// catches the releasing voice ([`VoiceCommand::Recapture`]).
    #[must_use]
    pub const fn with_redamper(mut self, on: bool) -> Self {
        self.redamper = on;
        self
    }

    /// These rules with CC 66 as the sostenuto, or not.
    #[must_use]
    pub const fn with_sostenuto(mut self, on: bool) -> Self {
        self.sostenuto = on;
        self
    }

    /// These rules with `range` as what a full pitch bend spans.
    #[must_use]
    pub const fn with_bend_range(mut self, range: Semitones) -> Self {
        self.bend_range = range;
        self
    }

    /// These rules with `range` as what a full Per-Note Pitch Bend spans.
    #[must_use]
    pub const fn with_per_note_bend_range(mut self, range: Semitones) -> Self {
        self.per_note_bend_range = range;
        self
    }

    /// These rules with `channels` as the Rhythm Channels
    /// ([`VoiceConfig::rhythm_channels`]).
    #[must_use]
    pub const fn with_rhythm_channels(mut self, channels: Set<MidiChannel>) -> Self {
        self.rhythm_channels = channels;
        self
    }

    /// These rules with Rhythm Channels ignoring what GM2 only recommends they
    /// ignore, or not ([`VoiceConfig::recommended_ignores`]).
    #[must_use]
    pub const fn with_recommended_ignores(mut self, on: bool) -> Self {
        self.recommended_ignores = on;
        self
    }
}

impl VoiceConfig {
    /// These rules with room for `capacity` tuning programs.
    #[must_use]
    pub const fn with_tuning_capacity(mut self, capacity: Capacity) -> Self {
        self.tuning = capacity;
        self
    }
}

impl Default for VoiceConfig {
    /// [`VoiceConfig::poly`] of [`DEFAULT_POLYPHONY`](VoiceConfig::DEFAULT_POLYPHONY) voices.
    fn default() -> Self {
        Self::poly(Self::DEFAULT_POLYPHONY)
    }
}

/// One voice a note becomes: what [`Patch::voices`] hands the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceSpec {
    /// Its exclusive group, `None` for none. A voice of a group, when it
    /// starts, ends every other voice of the same group and scope that a
    /// different strike started, on any channel. The voices one strike starts
    /// (a stereo pair) never end each other.
    pub group: Option<NonZeroU16>,
    /// What a group is scoped to: a plain id the patch chooses (a SoundFont
    /// gives its preset's number). Groups of different scopes are unrelated.
    pub scope: u32,
    /// The patch's own name for the voice (a region number), given back in
    /// [`VoiceCommand::Start`]. It is also how a mono or legato channel matches a
    /// prior voice to the same layer of the next key: equal tags are the same
    /// layer.
    pub tag: u32,
}

/// A glide a note starts or moves with: the voice's pitch starts at `from`'s
/// and reaches the note's own in `time`, at a constant rate in cents (a straight
/// line in pitch), as the channel's Portamento Time says (General MIDI 2 section
/// 3.3.3). It comes from Portamento On (CC 65) or a Portamento Control (CC 84,
/// M1 p.16: the key the subsequent note glides from).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    /// The key the glide leaves. Its pitch is the key's, with the channel's
    /// bend on it as on the note's own (pitch bend offsets the pitch used by
    /// both the Portamento Control starting note and the target Note-On).
    pub from: NoteNumber,
    /// How far the key it leaves sounds from equal temperament on this channel
    /// (its [MIDI Tuning](crate::VoiceCommand::Start::tune)).
    pub from_tune: Semitones,
    /// How long it takes to arrive.
    pub time: Seconds,
}

/// Where a Note On's glide would come from, resolved from the channel before the
/// note is placed.
#[derive(Debug, Clone, Copy)]
struct GlideSource {
    /// The Portamento Control's key, which the note consumes.
    ptc: Option<NoteNumber>,
    /// The key last struck on the channel, if Portamento is on.
    previous: Option<NoteNumber>,
}

impl GlideSource {
    /// The key a glide leaves for a note that starts: the Portamento Control's,
    /// else the previous key.
    fn start(self) -> Option<NoteNumber> {
        self.ptc.or(self.previous)
    }
}

/// A patch says which voices a note starts.
pub trait Patch {
    /// Calls `spec` once for each voice a strike of `key` at `velocity` on
    /// `channel` starts. A patch that starts one voice calls it once.
    fn voices(
        &self,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
        spec: &mut dyn FnMut(VoiceSpec),
    );

    /// Whether a Note Off ends a strike of `key` on the Rhythm Channel `channel`
    /// ([`VoiceConfig::rhythm_channels`]), asked at the strike. GM2 section
    /// 2.8.1 has a Note Off ignored there but for note 88 of the Orchestra Set
    /// and notes 47 to 84 of the SFX Set: a patch playing one of those answers
    /// `true` for them.
    fn rhythm_note_ends_at_note_off(&self, _channel: MidiChannel, _key: NoteNumber) -> bool {
        false
    }
}

/// What the instrument must do, in order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VoiceCommand {
    /// Start a voice. With `steal`, in the slot that voice leaves, which it
    /// cuts; without, in a free slot.
    Start {
        /// The new voice.
        id: VoiceId,
        /// Its channel.
        channel: MidiChannel,
        /// Its key.
        key: NoteNumber,
        /// How far the key sounds from its equal-tempered pitch: what the
        /// channel's tuning program stores for it (MIDI Tuning Standard) and
        /// the channel's Scale/Octave offset, in semitones, on top of the
        /// channel's own [`Retune`](VoiceCommand::Retune). Zero in equal temperament
        /// and on a Rhythm Channel.
        tune: Semitones,
        /// The strike's velocity, at least 1.
        velocity: Velocity,
        /// What the patch said.
        spec: VoiceSpec,
        /// The voice it takes the slot of.
        steal: Option<VoiceId>,
        /// The glide it starts with, if the channel has Portamento on or a
        /// Portamento Control pending.
        glide: Option<Glide>,
    },
    /// Move a sounding voice to a new key without a new attack (legato, or the
    /// voice a Portamento Control names). A Portamento Control may name a voice
    /// that is releasing: it leaves its release and sounds as a struck one.
    Retarget {
        /// The voice.
        id: VoiceId,
        /// The new key.
        key: NoteNumber,
        /// The new key's tuning (see [`VoiceCommand::Start`]'s `tune`).
        tune: Semitones,
        /// The new velocity.
        velocity: Velocity,
        /// The glide to the new key, if there is one: the voice's pitch
        /// starts at the glide's key (an immediate jump there, M1 p.16) and
        /// reaches the new key's in the glide's time; without one it moves at
        /// once.
        glide: Option<Glide>,
    },
    /// Let a voice go into its release.
    Release {
        /// The voice.
        id: VoiceId,
        /// The release velocity: the note-off's, or [`Velocity::CENTER`]
        /// (M2-104 Appendix D.3.1's value for a MIDI 1.0 note-off) when a pedal
        /// or a panic let it go.
        velocity: Velocity,
    },
    /// Silence a voice at once and free its slot.
    Cut(VoiceId),
    /// Let a voice go into a short release of the instrument's own choosing,
    /// whatever its envelope's release is and whatever holds it: the rapid
    /// termination of an exclusive class (SF2 2.04 section 8.1.2, generator
    /// 57). The voice still exists until it fades; the core counts it as
    /// released (so it is the first to give way), and a later note-off, pedal
    /// or panic has nothing left to release in it. Only a voice of an
    /// exclusive group is ever damped, so an instrument without
    /// [`VoiceConfig::exclusive_groups`] never sees this command.
    Damp(VoiceId),
    /// The damper caught a releasing voice ([`VoiceConfig::redamper`]): the
    /// voice returns to its envelope's decay or sustain if its level is above
    /// the sustain level, and is otherwise left to its release (GM2 section
    /// 3.3.7). The core counts it as kept by the pedal; a voice that ends
    /// anyway leaves the table as usual.
    Recapture(VoiceId),
    /// A per-note controller of a voice's Note Number took a value (M2-104
    /// section 7.4): sent when the message arrives, for each voice of that note
    /// that has not been detached, and when a voice starts, for each value the
    /// note already holds (a controller is persistent state, section 7.4.15.2).
    Control {
        /// The voice.
        id: VoiceId,
        /// The controller and its value.
        control: NoteControl,
    },
    /// A voice's per-note controllers return to their defaults (Per-Note
    /// Management Reset, section 7.4.5), whatever it keeps sounding.
    ResetControls(VoiceId),
    /// A sounding voice's tuning changed: its key now sounds `tune` from its
    /// equal-tempered pitch (see [`VoiceCommand::Start`]'s `tune`), moving with no
    /// new attack. Sent when a real-time tuning message or a Tuning Program or
    /// Bank Select reaches a note that sounds (MTS: the note is re-tuned instantly while it continues to sound), never
    /// for a non-real-time one.
    Tune {
        /// The voice.
        id: VoiceId,
        /// Its tuning.
        tune: Semitones,
    },
    /// A channel's pitch moved: its notes sound `bend` away from their keys.
    /// Sent for each channel a bend, its sensitivity or a reset reaches.
    Retune {
        /// The channel.
        channel: MidiChannel,
        /// The wheel's position times the sensitivity, plus the device's master tuning.
        bend: Semitones,
    },
}

/// What a key sounds from equal temperament, in the two parts that the tuning
/// messages move apart: a real-time message updates the sounding notes with what
/// it carries, and not with what a non-real-time one stored before (MTS, CA-020
/// and CA-021).
#[derive(Debug, Clone, Copy, PartialEq)]
struct KeyTuning {
    /// The tuning program's.
    table: Semitones,
    /// The channel's Scale/Octave offset.
    octave: Semitones,
}

impl KeyTuning {
    fn total(self) -> Semitones {
        self.table + self.octave
    }
}

/// Which part of the sounding notes' tuning a message updates.
#[derive(Debug, Clone, Copy)]
enum Retuning {
    Table,
    Octave,
}

#[derive(Debug, Clone, Copy)]
struct Note {
    id: VoiceId,
    /// The per-note id of the strike that started it (or last moved it): what
    /// [`PerNoteState`] addresses its controllers by.
    note: NoteId,
    /// The strike that started it (or last moved it).
    strike: u64,
    channel: MidiChannel,
    key: NoteNumber,
    /// What the key sounds from equal temperament: what the voice was last told.
    tuning: KeyTuning,
    group: Option<NonZeroU16>,
    scope: u32,
    tag: u32,
    holds: Holds,
    released: bool,
    /// Whether a Note Off ends it: not most notes of a Rhythm Channel.
    ends_at_note_off: bool,
    /// Already told to fade quickly: told only once.
    damped: bool,
    /// What the note-off said, for the release a pedal later lets through.
    off_velocity: Velocity,
}

impl Note {
    /// The voice is a new strike's: that key is down, nothing else keeps it, and it
    /// is not releasing. A sostenuto latch on an open voice stays.
    fn strike_again(&mut self) {
        let latched = !self.released && self.holds.is_caught_by_sostenuto();
        self.holds = Holds::struck();
        if latched {
            self.holds.sostenuto_down();
        }
        self.released = false;
    }
}

/// A channel's keys that are down, most recent last. Fixed capacity.
#[derive(Debug, Clone, Copy)]
struct KeyStack {
    len: usize,
    keys: [(NoteNumber, Velocity); DOWN_KEYS],
}

impl KeyStack {
    const NONE: KeyStack = KeyStack {
        len: 0,
        keys: [(NoteNumber::MAX, Velocity::MIN); DOWN_KEYS],
    };

    /// `key` is the most recent. The oldest goes if the stack is full.
    fn push(&mut self, key: NoteNumber, velocity: Velocity) {
        self.remove(key);
        if self.len == DOWN_KEYS {
            self.keys.copy_within(1.., 0);
            self.len -= 1;
        }
        self.keys[self.len] = (key, velocity);
        self.len += 1;
    }

    /// Takes `key` out; whether it was there.
    fn remove(&mut self, key: NoteNumber) -> bool {
        let Some(at) = self.keys[..self.len].iter().position(|k| k.0 == key) else {
            return false;
        };
        self.keys.copy_within(at + 1..self.len, at);
        self.len -= 1;
        true
    }

    fn top(&self) -> Option<(NoteNumber, Velocity)> {
        self.len.checked_sub(1).map(|i| self.keys[i])
    }
}

/// What a channel starts with: General MIDI 2's initial values, with a pitch wheel
/// that spans `bend_range`.
fn initial_values(bend_range: Semitones) -> InitialValues {
    InitialValues {
        bend_range,
        ..INITIAL_VALUES
    }
}

/// The note logic. See the module docs.
#[derive(Debug)]
pub struct VoiceAllocator {
    rules: VoiceConfig,
    /// Sorted by id: voices are appended as they start.
    notes: Vec<Note>,
    sustain: [bool; CHANNELS],
    sostenuto: [SostenutoPedal; CHANNELS],
    /// Each channel is its own Basic Channel, with its Omni and Mono or Poly
    /// flags.
    modes: [Receiver; CHANNELS],
    /// What each channel has been told that outlives its notes.
    channels: [ControllerState; CHANNELS],
    /// The device's own volume, balance and tuning (Universal Device Control).
    master: Master,
    /// The MIDI Tuning Standard's programs and the channels' octave offsets.
    tuning: Store,
    next: u64,
    strike: u64,
    keys_down: [KeyStack; CHANNELS],
    /// The per-note controllers (section 7.4), for this Group's channels.
    per_note: PerNoteState<NoteId>,
    /// The per-note id the next note takes.
    minted: NoteId,
    /// What the per-note state said of the message being read.
    events: Vec<NoteEvent<NoteId>>,
    /// The per-note notes whose voices left the table in this step.
    retired: Vec<Retired>,
    /// The id of the note being started, which the voices it starts take.
    strike_note: NoteId,
    /// Whether a Note Off ends the note being started.
    strike_ends_at_note_off: bool,
    out: Vec<VoiceCommand>,
}

/// Each channel's mode flags at the rules' `mode`, the channel its own Basic
/// Channel.
fn fresh_modes(mode: Mode) -> [Receiver; CHANNELS] {
    let flags = if mode == Mode::Poly {
        channel_mode::Mode::OmniOffPoly
    } else {
        channel_mode::Mode::OmniOffMono
    };
    let mut modes = [Receiver::new(MidiChannel::MIN, flags); CHANNELS];
    for (receiver, channel) in modes.iter_mut().zip(MidiChannel::all()) {
        *receiver = Receiver::new(channel, flags);
    }
    modes
}

/// A per-note note a voice left: where the per-note state has it, and its id.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Retired {
    channel: MidiChannel,
    key: NoteNumber,
    note: NoteId,
}

impl Retired {
    /// The per-note note `voice` sounds.
    fn from_note(voice: &Note) -> Self {
        Self {
            channel: voice.channel,
            key: voice.key,
            note: voice.note,
        }
    }
}

impl Clone for VoiceAllocator {
    /// A copy with its tables as roomy as the original's: a derived clone
    /// would shrink them to their length, and `step` must never grow them.
    fn clone(&self) -> Self {
        let mut notes = Vec::with_capacity(self.notes.capacity());
        notes.extend_from_slice(&self.notes);
        Self {
            rules: self.rules,
            notes,
            sustain: self.sustain,
            sostenuto: self.sostenuto,
            modes: self.modes,
            channels: self.channels,
            master: self.master,
            tuning: self.tuning.clone(),
            next: self.next,
            strike: self.strike,
            keys_down: self.keys_down,
            per_note: self.per_note.clone(),
            minted: self.minted,
            events: Vec::with_capacity(self.events.capacity()),
            retired: Vec::with_capacity(self.retired.capacity()),
            strike_note: self.strike_note,
            strike_ends_at_note_off: self.strike_ends_at_note_off,
            out: Vec::with_capacity(self.out.capacity()),
        }
    }
}

impl VoiceAllocator {
    /// A core for `rules`. Allocates its tables; `step` never does.
    #[must_use]
    pub fn new(rules: VoiceConfig) -> Self {
        let polyphony = rules.polyphony.get();
        Self {
            notes: Vec::with_capacity(polyphony + 1),
            out: Vec::with_capacity(2 * polyphony + CHANNELS + MAX_SPECS * (2 + NOTE_CONTROLS)),
            rules,
            sustain: [false; CHANNELS],
            sostenuto: [SostenutoPedal::default(); CHANNELS],
            modes: fresh_modes(rules.mode),
            channels: [ControllerState::new(initial_values(rules.bend_range)); CHANNELS],
            master: Master::new(),
            tuning: Store::new(rules.tuning),
            next: 1,
            strike: 0,
            keys_down: [KeyStack::NONE; CHANNELS],
            per_note: PerNoteState::new(GroupsSpanned::MIN, rules.per_note_bend_range),
            minted: NoteId::FIRST_MINTED,
            events: Vec::with_capacity(NOTE_EVENTS),
            retired: Vec::with_capacity(2 * polyphony + MAX_SPECS + 2),
            strike_note: NoteId::default(),
            strike_ends_at_note_off: true,
        }
    }

    /// Forgets every note, pedal, controller, bend, key that is down and per-note
    /// controller: a fresh start. No command is returned; the instrument returns
    /// its pitches to centre. Ids are not reused.
    pub fn reset(&mut self) {
        self.forget_notes();
        self.per_note.clear();
        self.channels = [ControllerState::new(initial_values(self.rules.bend_range)); CHANNELS];
        self.modes = fresh_modes(self.rules.mode);
        self.master = Master::new();
        self.tuning.clear_offsets();
    }

    /// Forgets every note, pedal and key that is down, and keeps the channels'
    /// controllers and the per-note controllers: a channel's wheel, sensitivity
    /// and modulation, and what a Note Number was told, are controller state,
    /// which outlives its notes.
    /// No command is returned; the instrument ends its voices.
    pub fn forget_notes(&mut self) {
        for n in &self.notes {
            self.per_note.end(Self::address(n.channel), n.key, n.note);
        }
        self.notes.clear();
        self.sustain = [false; CHANNELS];
        self.sostenuto = [SostenutoPedal::default(); CHANNELS];
        self.keys_down = [KeyStack::NONE; CHANNELS];
    }

    /// Writes the state of every channel, as the messages that set it, for the
    /// instrument that takes over: each channel's `ControllerState` as messages (the controllers, pressure, wheel and
    /// registered controllers that differ from a fresh channel's), a pedal
    /// that is down as CC 64 at 127, and a Mono or Poly mode other than the
    /// rules' as its Mode message. Every message is a MIDI 2.0 Channel
    /// Voice message in `group`, in channel order, and at most
    /// [`CHASE_MESSAGES`](Self::CHASE_MESSAGES) of them.
    ///
    /// **Not carried:** the notes (a sounding note is not struck again, so the
    /// successor has none to follow), the sostenuto's captured keys, the
    /// per-note controllers, the key a portamento glides from and the
    /// device's master volume, balance and tuning (System Exclusive, which no
    /// channel message says). A program
    /// and bank are the instrument's, not the core's.
    pub fn chase(&self, group: Group, mut emit: impl FnMut(Ump)) {
        let fresh = ControllerState::new(initial_values(self.rules.bend_range));
        let modes = fresh_modes(self.rules.mode);
        for ((i, state), channel) in self.channels.iter().enumerate().zip(MidiChannel::all()) {
            let address = Address { group, channel };
            let mut send = |v: ChannelVoice| emit(Message::Midi2ChannelVoice(address, v).into());
            let mono = |r: &Receiver| {
                matches!(
                    r.mode(),
                    channel_mode::Mode::OmniOnMono | channel_mode::Mode::OmniOffMono
                )
            };
            if mono(&self.modes[i]) != mono(&modes[i]) {
                let (controller, value) = if mono(&self.modes[i]) {
                    (
                        ControllerNumber::MONO_MODE_ON,
                        const { U7::new(1).unwrap() },
                    )
                } else {
                    (ControllerNumber::POLY_MODE_ON, U7::MIN)
                };
                send(ChannelVoice::ControlChange {
                    controller,
                    value: ControlValue::from(value),
                });
            }
            state.chase(&fresh, &mut send);
            if self.sustain[i] {
                send(ChannelVoice::ControlChange {
                    controller: ControllerNumber::DAMPER_PEDAL,
                    value: ControlValue::MAX,
                });
            }
        }
    }

    /// The most messages [`chase`](Self::chase) writes: every channel's
    /// [`ControllerState::CHASE_MESSAGES`], its pedal and its mode.
    pub const CHASE_MESSAGES: usize = CHANNELS * (ControllerState::CHASE_MESSAGES + 2);

    /// Data Increment or Decrement (CC 96 and 97) on registered parameter
    /// `rpn` of `channel`, by RP-018. A MIDI 2.0 Protocol gives those
    /// controllers no parameter function (M2-104 Appendix D.3.3), so
    /// [`step`](Self::step) reads them as any other controller; a MIDI 1.0 input
    /// calls this with the parameter its translator has selected
    /// ([`Translator::selected_registered`](tutti_ump::translation::Translator::selected_registered)).
    /// A parameter the channel keeps no value for changes nothing.
    pub fn step_parameter(
        &mut self,
        channel: MidiChannel,
        rpn: Rpn,
        step: DataStep,
    ) -> &[VoiceCommand] {
        self.out.clear();
        self.events.clear();
        if let Some(data) = self.channels[channel.index()].step_data(rpn, step) {
            let value = ControlValue::from(data);
            let message = ChannelVoice::RegisteredController {
                controller: rpn,
                value,
            };
            self.apply_registered_controller(channel, rpn, value, message);
        }
        &self.out
    }

    /// Where `channel`'s pitch stands now: its wheel over its sensitivity, and
    /// the device's master tuning. What the last
    /// [`VoiceCommand::Retune`] for it said.
    #[must_use]
    pub fn channel_pitch(&self, channel: MidiChannel) -> Semitones {
        self.pitch(channel)
    }

    /// Every channel's [`ControllerState`], by channel number.
    #[must_use]
    pub fn channels(&self) -> &[ControllerState; 16] {
        &self.channels
    }

    /// What `channel` has been told apart from its notes: its controllers,
    /// pressure, pitch wheel and tuning, and portamento switches. The
    /// instrument reads the ones it renders (modulation, volume, pan,
    /// expression) from it when it makes a block.
    #[must_use]
    pub fn channel(&self, channel: MidiChannel) -> &ControllerState {
        &self.channels[channel.index()]
    }

    /// What holds `id` open, if it is a voice the core knows and has not
    /// released (nothing keeps a released note open; its [`phase`](Self::phase)
    /// says so).
    #[must_use]
    pub fn holds(&self, id: VoiceId) -> Option<Holds> {
        self.note(id).filter(|n| !n.released).map(|n| n.holds)
    }

    /// What holds `id` open or whether it is released, if the core knows it.
    #[must_use]
    pub fn phase(&self, id: VoiceId) -> Option<Phase> {
        self.note(id)
            .map(|n| match (n.released, n.holds.is_key_down()) {
                (true, _) => Phase::Releasing,
                (false, true) => Phase::Key,
                (false, false) => Phase::Pedal,
            })
    }

    fn note(&self, id: VoiceId) -> Option<&Note> {
        self.notes
            .binary_search_by_key(&id, |n| n.id)
            .ok()
            .map(|i| &self.notes[i])
    }

    fn push(&mut self, c: VoiceCommand) {
        debug_assert!(self.out.len() < self.out.capacity(), "command buffer full");
        if self.out.len() < self.out.capacity() {
            self.out.push(c);
        }
    }

    /// Reads one message on `channel`, with `level` to ask about the voices
    /// that exist (the envelope level of a voice, `None` when it has ended), and
    /// returns what to do. The slice is valid until the next call.
    ///
    /// # Registered parameters
    ///
    /// A Registered Controller sets the channel's pitch bend sensitivity (RPN
    /// 0), Channel Fine and Coarse Tuning (1 and 2), Tuning Program and Bank
    /// Select (3 and 4) and Modulation Depth Range (5). A Relative Registered
    /// Controller (M2-104 section 7.4.8) adds its two's complement delta to the
    /// value the channel holds for one of those and then takes the same path as
    /// an absolute one. The sum saturates at the ends of the 32-bit word, which
    /// the specification leaves open, so a nudge up from the top stays at the
    /// top. Any other parameter and every Relative Assignable Controller have no
    /// value here to add to and are ignored, and Data Increment and Decrement
    /// (CC 96 and 97) are not read. The per-note messages are [`PerNoteState`]'s.
    pub fn step<P: Patch + ?Sized>(
        &mut self,
        channel: MidiChannel,
        message: ChannelVoice,
        patch: &P,
        level: impl Fn(VoiceId) -> Option<Amplitude>,
    ) -> &[VoiceCommand] {
        let levels: Levels<'_> = &level;
        self.out.clear();
        self.events.clear();
        self.retired.clear();
        match message {
            // A MIDI 2.0 Note On at velocity 0 is a Note On (M2-104 section
            // 7.4.2), played as quietly as there is. A MIDI 1.0 one is a Note
            // Off, and `widen` has already made it one.
            ChannelVoice::NoteOn {
                note,
                velocity,
                attribute,
            } => {
                self.begin(channel, note, attribute);
                self.note_on(channel, note, velocity.max(Velocity::new(1)), patch, levels);
            }
            ChannelVoice::NoteOff { note, velocity, .. } => {
                self.note_off(channel, note, velocity, patch, levels);
            }
            ChannelVoice::ControlChange { controller, value } => {
                self.apply_control_change(channel, controller, value);
            }
            ChannelVoice::ChannelPressure(pressure) => self.apply_pressure(channel, pressure),
            ChannelVoice::PitchBend(bend) => self.apply_wheel(channel, bend),
            // The channel's registered parameters: the pitch bend sensitivity
            // (RPN 0), the Channel Fine and Coarse Tuning (RP-022: RPN 1 and 2) and
            // the Modulation Depth Range (CA-026: RPN 5). The data is the MIDI
            // 1.0 pair zero-extended (M2-115 section 4.1): `MSB << 7 | LSB` in
            // the top 14 bits.
            ChannelVoice::RegisteredController { controller, value } => {
                self.apply_registered_controller(channel, controller, value, message);
            }
            // RPN 0/7 is `PerNoteState`'s, a relative change of it too.
            ChannelVoice::RelativeRegisteredController {
                controller: Rpn::SENSITIVITY_OF_PER_NOTE_PITCH_BEND,
                ..
            } => {
                let address = Self::address(channel);
                self.events
                    .extend_from_slice(self.per_note.step(address, message));
            }
            // A change of the same parameters (M2-104 section 7.4.8): a two's
            // complement delta added to the value now stored. The spec does not
            // say what happens at the ends of the range; this core saturates, so
            // a nudge up from the top stays at the top instead of wrapping to the
            // bottom. A parameter the channel state does not hold has no value
            // to add to, and the message is ignored.
            ChannelVoice::RelativeRegisteredController { controller, data } => {
                if let Some(value) = self.channels[channel.index()].relative(controller, data) {
                    self.apply_registered_controller(channel, controller, value, message);
                }
            }
            // The per-note controllers, Per-Note Management and RPN 0/7 are
            // `PerNoteState`'s; this core carries what it says to the voices.
            ChannelVoice::RegisteredPerNoteController { .. }
            | ChannelVoice::AssignablePerNoteController { .. }
            | ChannelVoice::PerNotePitchBend { .. }
            | ChannelVoice::PolyPressure { .. }
            | ChannelVoice::PerNoteManagement { .. } => {
                let address = Self::address(channel);
                self.events
                    .extend_from_slice(self.per_note.step(address, message));
            }
            _ => {}
        }
        self.deliver();
        self.end_retired();
        &self.out
    }

    /// Reads one Universal System Exclusive message the instrument heard
    /// ([`Reader`](tutti_universal_sysex::universal::Reader) says who it was
    /// for), and returns what to do. The slice is valid until the next call.
    ///
    /// - **Master Volume and Balance** (M1 p.57) change the
    ///   [`master_gain`](Self::master_gain), which the instrument reads when it renders; no
    ///   command.
    /// - **Master Fine and Coarse Tuning** (CA-025) move every channel's pitch:
    ///   a [`VoiceCommand::Retune`] for each channel but the Rhythm Channels
    ///   ([`VoiceConfig::rhythm_channels`]).
    /// - **General MIDI System On, Level 2 System On and System Off** (M1 p.52,
    ///   GM2 section 4.9): all
    ///   currently sounding notes mute immediately ([`VoiceCommand::Cut`] for each),
    ///   and the device returns to its initial status: each channel's
    ///   controllers back to their defaults ([`INITIAL_VALUES`], which is
    ///   RP-015's reset and more: volume 100, pan centre, no registered
    ///   parameter kept), the pedals up, the keys that are down forgotten, and the master
    ///   tuning, volume and balance sent to all devices back to their defaults. On
    ///   is General MIDI's initial status, every channel polyphonic (GM2 section
    ///   2.5) and a wheel that spans 2 semitones (RP-003); Off is the instrument's
    ///   own initialized mode, the
    ///   [`VoiceConfig::mode`] and [`VoiceConfig::bend_range`] it was built with. A [`VoiceCommand::Retune`] follows for
    ///   every channel.
    /// - **The MIDI Tuning Standard** (`08`; tables: [`Capacity`]): a Single Note
    ///   Tuning Change and a dump store into the tuning program they name (bank 0 when
    ///   the message has no bank byte); a real-time change (and Scale/Octave Tuning, per
    ///   channel mask) answers a [`VoiceCommand::Tune`] for each sounding note whose key now
    ///   sounds elsewhere, a non-real-time one and a dump tell no voice. A program or bank
    ///   the core has no room for is ignored and counted ([`losses`](Self::losses)).
    ///   A Bulk Tuning Dump Request is answered with nothing: an instrument has no SysEx
    ///   output to reply on.
    /// - Identity Request and Reply are the device inquiry's (M1 p.40), a message
    ///   on a wire the instrument does not own: no command.
    pub fn apply_universal(&mut self, heard: Addressed) -> &[VoiceCommand] {
        self.out.clear();
        self.events.clear();
        self.retired.clear();
        match heard.message {
            Universal::RealTime(universal::RealTime::DeviceControl(message)) => {
                self.apply_device_control(heard.device_id, message);
            }
            Universal::NonRealTime(universal::NonRealTime::GeneralMidi(mode)) => {
                self.apply_general_midi(mode);
            }
            Universal::NonRealTime(universal::NonRealTime::MidiTuningStandard(message)) => {
                self.apply_tuning_setup(&message);
            }
            Universal::RealTime(universal::RealTime::MidiTuningStandard(message)) => {
                self.apply_real_time_tuning(&message);
            }
            // The inquiry's, and every message an instrument does not read.
            _ => {}
        }
        &self.out
    }

    /// Master Volume, Balance and Tuning.
    fn apply_device_control(&mut self, recipient: Recipient, message: device_control::Message) {
        match message {
            device_control::Message::MasterVolume(volume) => {
                self.master.set_volume(recipient, volume)
            }
            device_control::Message::MasterBalance(balance) => {
                self.master.set_balance(recipient, balance);
            }
            device_control::Message::MasterFineTuning(fine) => {
                self.master.set_fine(fine);
                self.retune_all();
            }
            device_control::Message::MasterCoarseTuning(coarse) => {
                self.master.set_coarse(coarse);
                self.retune_all();
            }
            // CA-024's effect parameters are the instrument's effects'.
            device_control::Message::GlobalParameterControl(_) => {}
        }
    }

    /// A Non-Real Time MIDI Tuning Standard message: it stores tunings and
    /// moves no sounding note (see [`apply_universal`](Self::apply_universal)).
    fn apply_tuning_setup(&mut self, message: &TuningSetup) {
        self.tuning.apply_non_real_time(message);
    }

    /// A Real Time MIDI Tuning Standard message: what it stores, the sounding
    /// notes it names follow.
    fn apply_real_time_tuning(&mut self, message: &TuningNow) {
        match self.tuning.apply_real_time(message) {
            Some(Stored::Program { bank, program }) => {
                let changes = match message {
                    TuningNow::NoteChange { changes, .. } => changes,
                    TuningNow::SingleNoteTuningChangeWithBank(change) => &change.changes,
                    // A Scale/Octave message stores channel offsets.
                    TuningNow::ScaleOctaveTuning1Byte(_) | TuningNow::ScaleOctaveTuning2Byte(_) => {
                        return;
                    }
                };
                self.retune_notes(Retuning::Table, |n, c| {
                    c.tuning_bank() == bank
                        && c.tuning_program() == program
                        && changes.as_slice().iter().any(|change| change.key == n.key)
                });
            }
            Some(Stored::Channels(channels)) => {
                self.retune_notes(Retuning::Octave, |n, _| channels.contains(n.channel));
            }
            None => {}
        }
    }

    /// Re-tunes the sounding notes `which` picks (with the state of their
    /// channel) to what their keys now sound in the `part` a message updated,
    /// telling the instrument of each that moved.
    fn retune_notes(&mut self, part: Retuning, which: impl Fn(&Note, &ControllerState) -> bool) {
        for i in 0..self.notes.len() {
            let n = self.notes[i];
            if !which(&n, &self.channels[n.channel.index()]) {
                continue;
            }
            let now = self.key_tuning(n.channel, n.key);
            let mut tuning = n.tuning;
            match part {
                Retuning::Table => tuning.table = now.table,
                Retuning::Octave => tuning.octave = now.octave,
            }
            self.notes[i].tuning = tuning;
            let tune = tuning.total();
            if tune != n.tuning.total() {
                self.push(VoiceCommand::Tune { id: n.id, tune });
                self.retune_per_note(n, tune);
            }
        }
    }

    /// The per-note pitch of `note` follows its key's new tuning: the voices of
    /// its strike that sound a bent pitch are told the new one, once, since the
    /// per-note state answers nothing for a tuning it already has.
    fn retune_per_note(&mut self, note: Note, tune: Semitones) {
        let address = Self::address(note.channel);
        let events = self.per_note.retune(address, note.key, note.note, tune);
        let Some(&NoteEvent::Control { control, .. }) = events.first() else {
            return;
        };
        for i in 0..self.notes.len() {
            if self.notes[i].note == note.note {
                let id = self.notes[i].id;
                self.push(VoiceCommand::Control { id, control });
            }
        }
    }

    /// [`tune_of`](Self::tune_of) in its two parts.
    fn key_tuning(&self, channel: MidiChannel, key: NoteNumber) -> KeyTuning {
        let state = &self.channels[channel.index()];
        let table = self
            .tuning
            .table(state.tuning_bank(), state.tuning_program())
            .filter(|_| !self.rules.rhythm_channels.contains(channel))
            .and_then(|table| table.get(key).pitch())
            .map_or(Semitones::new(0.0), |pitch| {
                pitch - Semitones::new(f64::from(key.get()))
            });
        KeyTuning {
            table,
            octave: self.tune_of(channel, key) - table,
        }
    }

    /// How far `key` sounds from equal temperament on `channel`: the table of
    /// the channel's tuning bank and program, and its Scale/Octave offset. The
    /// Rhythm Channel is key-based and takes none, like the master tuning.
    fn tune_of(&self, channel: MidiChannel, key: NoteNumber) -> Semitones {
        if self.rules.rhythm_channels.contains(channel) {
            return Semitones::new(0.0);
        }
        let state = &self.channels[channel.index()];
        self.tuning
            .offset(state.tuning_bank(), state.tuning_program(), channel, key)
    }

    /// Stores `table` as tuning program `program` of `bank`, replacing what it
    /// stored, without changing a sounding note (the instrument's initial tunings,
    /// or a host's; the messages that store one are
    /// [`apply_universal`](Self::apply_universal)'s).
    ///
    /// # Errors
    ///
    /// [`NoSuchTuning`] when the core has no such bank or program
    /// ([`VoiceConfig::tuning`]); it is not counted, the caller has it.
    pub fn store_tuning(
        &mut self,
        bank: U7,
        program: U7,
        table: KeyTable,
    ) -> Result<(), NoSuchTuning> {
        self.tuning.set_table(bank, program, table)
    }

    /// The table of tuning program `program` of `bank`, if the core has it.
    #[must_use]
    pub fn tuning(&self, bank: U7, program: U7) -> Option<&KeyTable> {
        self.tuning.table(bank, program)
    }

    /// What the core could not keep, cumulative: the tuning messages
    /// [refused](Losses::refused) for a bank or program it has no room for,
    /// which changed nothing (a dump, a Single Note Tuning Change, or a Tuning
    /// Bank or Program Select; MTS: such a message is ignored), and the per-note
    /// values and notes [evicted](Losses::evicted) from a full table
    /// ([`PerNoteState::losses`]).
    #[must_use]
    pub fn losses(&self) -> Losses {
        let mut losses = self.tuning.losses();
        losses += self.per_note.losses();
        losses
    }

    /// The gain the instrument's output is multiplied by: the Master Volume and
    /// Balance sent to this device and to all of them (M1 p.57). Unity until a
    /// message says otherwise.
    #[must_use]
    pub fn master_gain(&self) -> MasterGain {
        MasterGain::from_master(&self.master)
    }

    /// Tells the instrument where every channel's pitch stands now.
    fn retune_all(&mut self) {
        for channel in MidiChannel::all() {
            if self.rules.rhythm_channels.contains(channel) {
                continue;
            }
            let bend = self.pitch(channel);
            self.push(VoiceCommand::Retune { channel, bend });
        }
    }

    /// General MIDI System On or Off (see [`apply_universal`](Self::apply_universal)).
    fn apply_general_midi(&mut self, mode: gm::Mode) {
        // GM2 section 4.9.1: the initial status, whose channels are in Mode 3
        // (section 2.5); its Pitch Bend range is Level 1's. Off returns to the
        // instrument's own.
        let (range, channel_mode) = match mode {
            gm::Mode::SystemOn | gm::Mode::Level2SystemOn => {
                (pitch_bend_sensitivity::DEFAULT.range(), Mode::Poly)
            }
            gm::Mode::SystemOff => (self.rules.bend_range, self.rules.mode),
        };
        for i in 0..self.notes.len() {
            let id = self.notes[i].id;
            self.push(VoiceCommand::Cut(id));
        }
        self.forget_notes();
        self.per_note.clear();
        self.channels = [ControllerState::new(initial_values(range)); CHANNELS];
        self.modes = fresh_modes(channel_mode);
        self.tuning.clear_offsets();
        general_midi_master::reset_to_initial_status(&mut self.master);
        self.retune_all();
    }

    /// Carries out a Registered Controller's data word on `channel`; `message`
    /// is what a parameter that is the per-note state's is read from.
    fn apply_registered_controller(
        &mut self,
        channel: MidiChannel,
        rpn: Rpn,
        value: ControlValue,
        message: ChannelVoice,
    ) {
        let data = DataEntry::from(value);
        match rpn {
            Rpn::PITCH_BEND_SENSITIVITY
            | Rpn::CHANNEL_FINE_TUNING
            | Rpn::CHANNEL_COARSE_TUNING
            | Rpn::MODULATION_DEPTH_RANGE => {
                if self.ignores_as_rhythm(channel) {
                    return;
                }
                if self.channels[channel.index()].set_registered(rpn, data) == Some(Changed::Pitch)
                {
                    self.retune(channel);
                }
            }
            // Tuning Program and Bank Select (MTS): the channel's current
            // tuning, effective at once on its sounding notes. A number the core
            // holds nothing for is ignored.
            Rpn::TUNING_PROGRAM_SELECT | Rpn::TUNING_BANK_SELECT => {
                let chosen = data.msb();
                let state = &mut self.channels[channel.index()];
                if rpn == Rpn::TUNING_PROGRAM_SELECT {
                    if !self.tuning.select_program(chosen) {
                        return;
                    }
                    state.set_tuning_program(chosen);
                } else {
                    if !self.tuning.select_bank(chosen) {
                        return;
                    }
                    state.set_tuning_bank(chosen);
                }
                self.retune_notes(Retuning::Table, |n, _| n.channel == channel);
            }
            _ => {
                let address = Self::address(channel);
                self.events
                    .extend_from_slice(self.per_note.step(address, message));
            }
        }
    }

    /// A Control Change the instrument does not own: the channel's state takes
    /// what it keeps ([`ControllerState::control`]); any other is the
    /// instrument's own. The Legato Footswitch (CC 68, M1 p.14: 40 to 7F is
    /// Legato) also changes how notes are placed.
    fn apply_controller(
        &mut self,
        channel: MidiChannel,
        controller: ControllerNumber,
        value: ControlValue,
    ) {
        let ch = channel.index();
        // Modulation Depth and Portamento On/Off (GM2 sections 3.3.2 and 3.3.8).
        let not_for_rhythm = matches!(
            controller,
            ControllerNumber::MODULATION_WHEEL | ControllerNumber::PORTAMENTO_ON_OFF
        ) || Some(controller) == ControllerNumber::MODULATION_WHEEL.lsb();
        if not_for_rhythm && self.ignores_as_rhythm(channel) {
            return;
        }
        self.channels[ch].control(controller, value);
        // The keys of a legato channel are only a stack while the channel is
        // monophonic.
        if controller == ControllerNumber::LEGATO_FOOTSWITCH
            && !value.to_u7().is_on()
            && self.base_mode(channel) == Mode::Poly
        {
            self.keys_down[ch] = KeyStack::NONE;
        }
    }

    /// The mode `channel`'s Mode messages left it in. A monophonic channel plays
    /// legato (M1 p.22) unless the rules are [`Mode::Mono`].
    fn base_mode(&self, channel: MidiChannel) -> Mode {
        match self.modes[channel.index()].mode() {
            channel_mode::Mode::OmniOnPoly | channel_mode::Mode::OmniOffPoly => Mode::Poly,
            channel_mode::Mode::OmniOnMono | channel_mode::Mode::OmniOffMono => {
                if self.rules.mode == Mode::Mono {
                    Mode::Mono
                } else {
                    Mode::Legato
                }
            }
        }
    }

    /// A Mode message on `channel`, its Basic Channel. Omni is recorded and
    /// changes nothing: a note receiver here takes each channel as its own.
    fn set_mode(&mut self, channel: MidiChannel, controller: ControllerNumber, value: U7) {
        self.modes[channel.index()].receive(channel, controller, value);
    }

    /// How many voices sound for `channel`: its Mode messages' mode, or Legato while
    /// the Legato Footswitch is down (M1 p.14: the footswitch turns monophonic legato response on and
    /// off, and turning it off returns the voice assignment mode to what it
    /// was).
    fn mode(&self, channel: MidiChannel) -> Mode {
        if self.rules.rhythm_channels.contains(channel) {
            Mode::Poly
        } else if self.channels[channel.index()].is_legato_on() {
            Mode::Legato
        } else {
            self.base_mode(channel)
        }
    }

    /// Where a Note On's glide comes from, and the channel's key last struck.
    /// The Portamento Control is consumed; Portamento On starts from the key
    /// struck before.
    fn glide_source(&mut self, channel: MidiChannel, key: NoteNumber) -> GlideSource {
        let state = &mut self.channels[channel.index()];
        let source = GlideSource {
            ptc: state.take_portamento_control(),
            previous: state.last_key().filter(|_| state.is_portamento_on()),
        };
        state.set_last_key(key);
        source
    }

    /// The glide a note on `key` makes from `from`, if the keys differ.
    fn glide(
        &self,
        channel: MidiChannel,
        from: Option<NoteNumber>,
        key: NoteNumber,
    ) -> Option<Glide> {
        let from = from.filter(|&f| f != key)?;
        let steps = self.channels[channel.index()].portamento_time_steps();
        let time = portamento_time::glide_time_between(from, key, steps);
        let from_tune = self.tune_of(channel, from);
        Some(Glide {
            from,
            from_tune,
            time,
        })
    }

    /// The per-note state is one Group's, the first.
    fn address(channel: MidiChannel) -> Address {
        Address::from(channel)
    }

    /// Starts a note in the per-note state: its id is the one the voices this
    /// message starts take, and what it holds is delivered after them.
    fn begin(&mut self, channel: MidiChannel, key: NoteNumber, attribute: Attribute) {
        self.strike_note = self.minted;
        self.minted = self.minted.next_minted();
        let tune = self.tune_of(channel, key);
        let events = self.per_note.start_tuned(
            Self::address(channel),
            key,
            attribute,
            tune,
            self.strike_note,
        );
        self.events.extend_from_slice(events);
    }

    /// Turns what the per-note state said into commands for the voices of
    /// each note it names.
    fn deliver(&mut self) {
        for e in 0..self.events.len() {
            let (note, control) = match self.events[e] {
                NoteEvent::Started { .. } => continue,
                NoteEvent::Control { id, control, .. } => (id, Some(control)),
                NoteEvent::Reset { id } => (id, None),
            };
            for i in 0..self.notes.len() {
                if self.notes[i].note == note {
                    let id = self.notes[i].id;
                    self.push(match control {
                        Some(control) => VoiceCommand::Control { id, control },
                        None => VoiceCommand::ResetControls(id),
                    });
                }
            }
        }
    }

    /// The voices `patch` makes of a strike.
    fn specs<P: Patch + ?Sized>(
        patch: &P,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
    ) -> ([VoiceSpec; MAX_SPECS], usize) {
        let mut specs = [VoiceSpec {
            group: None,
            scope: 0,
            tag: 0,
        }; MAX_SPECS];
        let mut count = 0;
        patch.voices(channel, key, velocity, &mut |s| {
            if count < MAX_SPECS {
                specs[count] = s;
                count += 1;
            }
        });
        (specs, count)
    }

    fn note_on<P: Patch + ?Sized>(
        &mut self,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
        patch: &P,
        levels: Levels<'_>,
    ) {
        self.strike += 1;
        self.strike_ends_at_note_off = !self.rules.rhythm_channels.contains(channel)
            || patch.rhythm_note_ends_at_note_off(channel, key);
        self.reconcile(levels);
        let source = self.glide_source(channel, key);
        if self.mode(channel) != Mode::Poly {
            self.play_mono(channel, key, velocity, patch, levels, source, false);
            return;
        }
        // A Portamento Control names a key that may sound: a voice on that
        // key, releasing or not, glides to the new Note-On's pitch without re-attacking, and no
        // new voice is assigned (M1 p.16).
        if let Some(from) = source.ptc
            && self.glide_voices(channel, from, key, velocity)
        {
            return;
        }
        if self.rules.retrigger == Retrigger::Replace {
            self.release_where(|n| n.channel == channel && n.key == key);
        }
        let (specs, count) = Self::specs(patch, channel, key, velocity);
        for &spec in &specs[..count] {
            self.start_poly(channel, key, velocity, spec, levels, source.start());
        }
    }

    /// Moves the sounding voices of `from` on `channel` to `key`, gliding, with
    /// no new attack: the open ones, else the releasing ones of the last strike
    /// there (M1 p.16: a currently sounding voice). A damped voice is being ended
    /// and is not moved. Whether there were any.
    fn glide_voices(
        &mut self,
        channel: MidiChannel,
        from: NoteNumber,
        key: NoteNumber,
        velocity: Velocity,
    ) -> bool {
        let glide = self.glide(channel, Some(from), key);
        let tune = self.tune_of(channel, key);
        let tuning = self.key_tuning(channel, key);
        let strike = self.strike;
        let of_source = |n: &Note| n.channel == channel && n.key == from && !n.damped;
        let open = self.notes.iter().any(|n| of_source(n) && !n.released);
        let tail = self.notes.iter().filter(|n| of_source(n)).map(|n| n.strike);
        let tail = tail.max();
        let mut moved = false;
        for i in 0..self.notes.len() {
            let n = &mut self.notes[i];
            let sounds = if open {
                !n.released
            } else {
                Some(n.strike) == tail
            };
            if of_source(n) && sounds {
                n.strike_again();
                n.ends_at_note_off = self.strike_ends_at_note_off;
                let old = Retired::from_note(n);
                n.key = key;
                n.tuning = tuning;
                n.strike = strike;
                let id = n.id;
                n.note = self.strike_note;
                self.retire(old);
                self.push(VoiceCommand::Retarget {
                    id,
                    key,
                    tune,
                    velocity,
                    glide,
                });
                moved = true;
            }
        }
        moved
    }

    /// Liveness is read on a note message only: a voice the instrument no
    /// longer has (it ended, as a sampler's does at its sample's end) leaves
    /// the table, so the polyphony, the steal and a return to a key that is down see
    /// what sounds.
    fn reconcile(&mut self, levels: Levels<'_>) {
        let retired = &mut self.retired;
        self.notes.retain(|n| {
            let alive = levels(n.id).is_some();
            let gone = Retired::from_note(n);
            if !alive && retired.len() < retired.capacity() && !retired.contains(&gone) {
                retired.push(gone);
            }
            alive
        });
    }

    /// A voice left the table: its per-note id is ended once no voice of the
    /// same strike remains ([`end_retired`](Self::end_retired)).
    fn retire(&mut self, note: Retired) {
        if self.retired.len() < self.retired.capacity() && !self.retired.contains(&note) {
            self.retired.push(note);
        }
    }

    /// Ends in the per-note state every note whose voices have all left the
    /// table, so its number stops moving it.
    fn end_retired(&mut self) {
        for i in 0..self.retired.len() {
            let gone = self.retired[i];
            if !self.notes.iter().any(|n| n.note == gone.note) {
                self.per_note
                    .end(Self::address(gone.channel), gone.key, gone.note);
            }
        }
    }

    /// A voice of an exclusive class ends the sounding voices of that class in
    /// its scope (SF2 2.04 section 8.1.2, generator 57), on any channel, never
    /// one of its own strike. The spec says rapidly terminated, not cut: the
    /// voices are told to [`VoiceCommand::Damp`], once, and count as released from
    /// then on. `except` is a (channel, tag) taken over in place instead
    /// (mono), which is not damped.
    fn damp_exclusive(&mut self, spec: VoiceSpec, except: Option<(MidiChannel, u32)>) {
        if !self.rules.exclusive_groups || spec.group.is_none() {
            return;
        }
        let strike = self.strike;
        for i in 0..self.notes.len() {
            let n = &mut self.notes[i];
            if n.group == spec.group
                && n.scope == spec.scope
                && n.strike != strike
                && !n.damped
                && except != Some((n.channel, n.tag))
            {
                n.damped = true;
                n.released = true;
                let id = n.id;
                self.push(VoiceCommand::Damp(id));
            }
        }
    }

    fn start_poly(
        &mut self,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
        spec: VoiceSpec,
        levels: Levels<'_>,
        from: Option<NoteNumber>,
    ) {
        self.damp_exclusive(spec, None);
        let steal = if self.notes.len() < self.rules.polyphony.get() {
            None
        } else if let Some(v) = self.victim(levels) {
            Some(v)
        } else {
            return;
        };
        self.start(channel, key, velocity, spec, steal, from);
    }

    /// Mono and legato: the channel has one note, and a new key takes over the
    /// voices of the note it had, layer by layer (equal tags), sounding or
    /// released (a released tail is cut, as on a monosynth). `returning` is the
    /// return to a key still down after the sounding one was let go: the
    /// stack is not pushed again.
    fn play_mono<P: Patch + ?Sized>(
        &mut self,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
        patch: &P,
        levels: Levels<'_>,
        source: GlideSource,
        returning: bool,
    ) {
        let ch = channel.index();
        let was_down = self.keys_down[ch].top().is_some();
        if !returning {
            self.keys_down[ch].push(key, velocity);
        }
        let sounding = self
            .notes
            .iter()
            .any(|n| n.channel == channel && !n.released);
        let legato = self.mode(channel) == Mode::Legato && (was_down || returning) && sounding;
        let portamento = self.channels[ch].is_portamento_on();
        let (specs, count) = Self::specs(patch, channel, key, velocity);
        let strike = self.strike;
        for &spec in &specs[..count] {
            self.damp_exclusive(spec, Some((channel, spec.tag)));
            // The prior voice of this layer, a sounding one before a tail.
            let prior = |notes: &[Note], released: bool| {
                notes.iter().position(|n| {
                    n.channel == channel
                        && n.tag == spec.tag
                        && n.strike != strike
                        && n.released == released
                })
            };
            let at = prior(&self.notes, false).or_else(|| prior(&self.notes, true));
            match at {
                // Legato moves a voice still open; a Portamento Control moves one
                // that sounds its source key, releasing or not (M1 p.16).
                Some(i)
                    if !self.notes[i].damped
                        && (legato && !self.notes[i].released
                            || source.ptc == Some(self.notes[i].key)) =>
                {
                    let id = self.notes[i].id;
                    // The voice leaves the Portamento Control's key (M1 p.16: an
                    // immediate pitch jump to that key, then a glide), else, with
                    // Portamento on, the key it sounded.
                    let from = source.ptc.or(portamento.then_some(self.notes[i].key));
                    let glide = self.glide(channel, from, key);
                    let tune = self.tune_of(channel, key);
                    let moved = Retired::from_note(&self.notes[i]);
                    self.notes[i].strike_again();
                    self.notes[i].key = key;
                    self.notes[i].tuning = self.key_tuning(channel, key);
                    self.notes[i].strike = strike;
                    self.notes[i].note = self.strike_note;
                    self.retire(moved);
                    self.push(VoiceCommand::Retarget {
                        id,
                        key,
                        tune,
                        velocity,
                        glide,
                    });
                }
                Some(i) => {
                    let id = self.notes[i].id;
                    self.start(channel, key, velocity, spec, Some(id), source.start());
                }
                None => self.start_poly(channel, key, velocity, spec, levels, source.start()),
            }
        }
        // Layers the new key lacks go.
        self.release_where(|n| n.channel == channel && n.strike != strike);
    }

    fn start(
        &mut self,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
        spec: VoiceSpec,
        steal: Option<VoiceId>,
        from: Option<NoteNumber>,
    ) {
        let glide = self.glide(channel, from, key);
        let tune = self.tune_of(channel, key);
        if let Some(v) = steal
            && let Ok(i) = self.notes.binary_search_by_key(&v, |n| n.id)
        {
            let gone = Retired::from_note(&self.notes.remove(i));
            self.retire(gone);
        }
        let id = VoiceId(self.next);
        self.next += 1;
        self.notes.push(Note {
            id,
            note: self.strike_note,
            strike: self.strike,
            channel,
            key,
            tuning: self.key_tuning(channel, key),
            group: spec.group,
            scope: spec.scope,
            tag: spec.tag,
            holds: Holds::struck(),
            released: false,
            ends_at_note_off: self.strike_ends_at_note_off,
            damped: false,
            off_velocity: Velocity::CENTER,
        });
        self.push(VoiceCommand::Start {
            id,
            channel,
            key,
            tune,
            velocity,
            spec,
            steal,
            glide,
        });
    }

    /// Who gives way, in one pass over the notes (which are in id order, so the
    /// first of equals is the oldest): released voices first, the quietest of
    /// them; then by [`Order`]. A strike's own voices are not candidates.
    fn victim(&self, levels: Levels<'_>) -> Option<VoiceId> {
        let Steal::By(order) = self.rules.steal else {
            return None;
        };
        let mut best: Option<(&Note, f64)> = None;
        for n in &self.notes {
            let level = levels(n.id).map_or(0.0, Amplitude::get);
            if n.strike == self.strike {
                continue;
            }
            let better = best.is_none_or(|(b, bl)| match (n.released, b.released) {
                (true, false) => true,
                (false, true) => false,
                (true, true) => level.total_cmp(&bl).is_lt(),
                (false, false) => match order {
                    Order::Oldest => false,
                    Order::Newest => true,
                    Order::Quietest => level.total_cmp(&bl).is_lt(),
                    Order::HighestNote => n.key > b.key,
                    Order::LowestNote => n.key < b.key,
                },
            });
            if better {
                best = Some((n, level));
            }
        }
        best.map(|(n, _)| n.id)
    }

    fn note_off<P: Patch + ?Sized>(
        &mut self,
        channel: MidiChannel,
        key: NoteNumber,
        velocity: Velocity,
        patch: &P,
        levels: Levels<'_>,
    ) {
        let ch = channel.index();
        self.reconcile(levels);
        self.per_note.note_off(Self::address(channel), key);
        if self.mode(channel) != Mode::Poly {
            let was_top = self.keys_down[ch].top().map(|k| k.0) == Some(key);
            if self.keys_down[ch].remove(key) {
                // A key that is down under the sounding one changes nothing; the
                // sounding one's release returns to the most recent key that is down.
                if !was_top {
                    return;
                }
                if let Some((back, v)) = self.keys_down[ch].top() {
                    self.strike += 1;
                    self.begin(channel, back, Attribute::NoAttributeData);
                    // The return glides from the key just let go, with Portamento
                    // on; it is a return, not a Portamento Control's note.
                    let source = GlideSource {
                        ptc: None,
                        previous: self.channels[ch].is_portamento_on().then_some(key),
                    };
                    self.channels[ch].set_last_key(back);
                    self.play_mono(channel, back, v, patch, levels, source, true);
                    return;
                }
            }
        }
        // A Note Off ends one strike: the oldest of the key's whose key is down
        // (M1 p.A-4: a transmitter sends one for each Note On).
        let open = |n: &Note| {
            n.channel == channel
                && n.key == key
                && !n.released
                && n.holds.is_key_down()
                && n.ends_at_note_off
        };
        let strikes = self.notes.iter().filter(|n| open(n)).map(|n| n.strike);
        let Some(strike) = strikes.min() else {
            return;
        };
        let pedal = self.sustain[ch];
        self.each_note(
            |n| open(n) && n.strike == strike,
            |n| {
                n.off_velocity = velocity;
                n.holds.key_up(pedal).is_now()
            },
        );
    }

    /// Damper Pedal on `channel`: the pedals and panics below are that channel's alone. A
    /// zone's Manager Channel messages that M1-100 section 2.3.1 makes zone-wide arrive here
    /// already sent on each channel of the zone: whatever receives MPE expands them before
    /// it steps this.
    fn set_damper(&mut self, channel: MidiChannel, down: bool) {
        if self.ignores_as_rhythm(channel) {
            return;
        }
        let was = core::mem::replace(&mut self.sustain[channel.index()], down);
        if !down {
            self.each_note(|n| n.channel == channel, |n| n.holds.sustain_up().is_now());
        } else if !was && self.rules.redamper {
            for i in 0..self.notes.len() {
                let n = &mut self.notes[i];
                if n.channel == channel && !n.damped && n.holds.redamp() {
                    n.released = false;
                    let id = n.id;
                    self.push(VoiceCommand::Recapture(id));
                }
            }
        }
    }

    fn set_sostenuto(&mut self, channel: MidiChannel, down: bool) {
        // The pedal acts on the change, so a value that repeats it latches no
        // later note.
        if self.ignores_as_rhythm(channel)
            || !self.rules.sostenuto
            || !self.sostenuto[channel.index()].turn(down)
        {
            return;
        }
        if down {
            self.each_note(
                |n| n.channel == channel,
                |n| {
                    n.holds.sostenuto_down();
                    false
                },
            );
        } else {
            self.each_note(
                |n| n.channel == channel,
                |n| n.holds.sostenuto_up().is_now(),
            );
        }
    }

    /// The controllers that end `channel`'s notes ([`ControllerNumber::stop`]).
    fn stop(&mut self, channel: MidiChannel, stop: Stop) {
        self.keys_down[channel.index()] = KeyStack::NONE;
        match stop {
            // All Notes Off releases, and a pedal still holds what it holds.
            Stop::Release => {
                self.note_off_keys_down(channel);
                let pedal = self.sustain[channel.index()];
                self.each_note(|n| n.channel == channel, |n| n.holds.key_up(pedal).is_now());
            }
            Stop::Cut => {
                let mut i = 0;
                while i < self.notes.len() {
                    if self.notes[i].channel == channel {
                        let id = self.notes[i].id;
                        self.push(VoiceCommand::Cut(id));
                        let gone = Retired::from_note(&self.notes.remove(i));
                        self.retire(gone);
                    } else {
                        i += 1;
                    }
                }
            }
        }
    }

    /// Tells the per-note state of a Note Off for each strike of `channel` whose
    /// key is down.
    fn note_off_keys_down(&mut self, channel: MidiChannel) {
        let address = Self::address(channel);
        for n in &self.notes {
            if n.channel == channel && n.holds.is_key_down() {
                while self.per_note.note_off(address, n.key).is_some() {}
            }
        }
    }

    /// Reset All Controllers (RP-015): the pedals go up, the channel's state
    /// returns ([`ControllerState::reset_all_controllers`]) and its pitch is
    /// told again. Polyphonic pressure for all notes resets to 0 (RP-015): the
    /// per-note state sets each stored Polyphonic Pressure of the channel to 0
    /// (M2-104 Appendix B.2 leaves the new per-note controllers alone, and Poly
    /// Pressure is not one of them). The parameter numbers go null in the
    /// translator, which keeps the selection.
    fn reset_all_controllers(&mut self, channel: MidiChannel) {
        self.set_damper(channel, false);
        self.set_sostenuto(channel, false);
        self.channels[channel.index()].reset_all_controllers();
        self.retune(channel);
        let events = self.per_note.reset_pressure(Self::address(channel));
        self.events.extend_from_slice(events);
    }

    /// What a Control Change does to `channel`: [`step`](Self::step)'s and a
    /// Reset All Controllers's one path.
    fn apply_control_change(
        &mut self,
        channel: MidiChannel,
        controller: ControllerNumber,
        value: ControlValue,
    ) {
        // A pedal and a Mode message read the 7 bits of MIDI 1.0; the channel's
        // state keeps what the message carried.
        let data = value.to_u7();
        match controller {
            ControllerNumber::DAMPER_PEDAL => self.set_damper(channel, data.is_on()),
            ControllerNumber::SOSTENUTO => self.set_sostenuto(channel, data.is_on()),
            ControllerNumber::RESET_ALL_CONTROLLERS => self.reset_all_controllers(channel),
            // GM2 section 2.5: a Mono Mode On for any M but 1 is ignored, its
            // All Notes Off with it.
            ControllerNumber::MONO_MODE_ON if data.get() != 1 => {}
            _ => match controller.stop() {
                Some(stop) => {
                    self.stop(channel, stop);
                    self.set_mode(channel, controller, data);
                }
                None => self.apply_controller(channel, controller, value),
            },
        }
    }

    fn apply_pressure(&mut self, channel: MidiChannel, pressure: ControlValue) {
        if self.ignores_as_rhythm(channel) {
            return;
        }
        self.channels[channel.index()].set_pressure(Normalized::round_from(pressure));
    }

    fn apply_wheel(&mut self, channel: MidiChannel, bend: BendValue) {
        if self.ignores_as_rhythm(channel) {
            return;
        }
        self.channels[channel.index()].set_wheel(Bipolar::round_from(bend));
        self.retune(channel);
    }

    /// Where `channel`'s pitch stands: its own wheel, and the device's master
    /// tuning (CA-025), which a Rhythm Channel does not take.
    fn pitch(&self, channel: MidiChannel) -> Semitones {
        let own = self.channels[channel.index()].pitch();
        if self.rules.rhythm_channels.contains(channel) {
            own
        } else {
            own + self.master.tuning()
        }
    }

    /// Whether `channel` is a Rhythm Channel ignoring what GM2 recommends it not
    /// respond to.
    fn ignores_as_rhythm(&self, channel: MidiChannel) -> bool {
        self.rules.recommended_ignores && self.rules.rhythm_channels.contains(channel)
    }

    /// Tells the instrument where `channel`'s pitch ended up.
    fn retune(&mut self, channel: MidiChannel) {
        let bend = self.pitch(channel);
        self.push(VoiceCommand::Retune { channel, bend });
    }

    fn release_where(&mut self, which: impl Fn(&Note) -> bool) {
        self.each_note(which, |_| true);
    }

    /// For each unreleased note `which` picks, `is_let_go` says whether its holds are
    /// gone; if so it is released and the instrument is told.
    fn each_note(
        &mut self,
        which: impl Fn(&Note) -> bool,
        mut is_let_go: impl FnMut(&mut Note) -> bool,
    ) {
        for i in 0..self.notes.len() {
            let n = &mut self.notes[i];
            if !n.released && which(n) && is_let_go(n) {
                n.released = true;
                let (id, velocity) = (n.id, n.off_velocity);
                self.push(VoiceCommand::Release { id, velocity });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tutti_general_midi::modulation_depth_range::modulation_depth;
    use tutti_midi1::control_change::ChannelState as ResetState;
    use tutti_midi1::parameter_number::Nrpn;
    use tutti_midi1::{U7, channel_voice::Message as Midi1};
    use tutti_ump::midi2::{PerNoteManagement, Pitch, RegisteredPerNoteController};
    use tutti_ump::per_note::LIVE_NOTES;
    use tutti_ump::reserved::MaybeReserved;
    use tutti_units::Normalized;
    use tutti_universal_sysex::tuning::{FrequencyData, KeyChange, KeyChanges};

    /// SplitMix64 from a fixed seed, for the random message tests.
    struct SplitMix64(u64);

    impl SplitMix64 {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }

    /// One voice per note, no group.
    struct One;
    impl Patch for One {
        fn voices(
            &self,
            _: MidiChannel,
            _: NoteNumber,
            _: Velocity,
            spec: &mut dyn FnMut(VoiceSpec),
        ) {
            spec(VoiceSpec {
                group: None,
                scope: 0,
                tag: 0,
            });
        }
    }

    /// Two layers per note, both in `group` of `scope` (a stereo pair when the
    /// group is not 0).
    struct Pair {
        group: u16,
        scope: u32,
    }
    impl Patch for Pair {
        fn voices(
            &self,
            _: MidiChannel,
            _: NoteNumber,
            _: Velocity,
            spec: &mut dyn FnMut(VoiceSpec),
        ) {
            for tag in 0..2 {
                spec(VoiceSpec {
                    group: NonZeroU16::new(self.group),
                    scope: self.scope,
                    tag,
                });
            }
        }
    }

    /// One voice in `group` of `scope`.
    struct Grouped {
        scope: u32,
    }
    impl Patch for Grouped {
        fn voices(
            &self,
            _: MidiChannel,
            _: NoteNumber,
            _: Velocity,
            spec: &mut dyn FnMut(VoiceSpec),
        ) {
            spec(VoiceSpec {
                group: NonZeroU16::new(7),
                scope: self.scope,
                tag: 0,
            });
        }
    }

    const POLY: VoiceConfig = VoiceConfig::poly(NonZeroUsize::new(4).unwrap());
    const MONO: VoiceConfig = VoiceConfig::mono();
    const LEGATO: VoiceConfig = VoiceConfig::legato();

    /// The instrument's side: the voices it has, in id order, carrying out the
    /// commands.
    struct Sim {
        core: VoiceAllocator,
        voices: Vec<Sounding>,
    }

    /// A voice the instrument has, and its envelope level.
    struct Sounding {
        id: VoiceId,
        level: Amplitude,
    }
    fn voice_id(n: u64) -> VoiceId {
        VoiceId::new(n)
    }
    fn release(n: u64) -> VoiceCommand {
        VoiceCommand::Release {
            id: voice_id(n),
            velocity: Velocity::CENTER,
        }
    }

    impl Sim {
        fn new(rules: VoiceConfig) -> Self {
            Self {
                core: VoiceAllocator::new(rules),
                voices: vec![],
            }
        }
        fn send<P: Patch>(
            &mut self,
            channel: u8,
            message: ChannelVoice,
            patch: &P,
        ) -> Vec<VoiceCommand> {
            let voices = &self.voices;
            let commands = self
                .core
                .step(MidiChannel::new(channel).unwrap(), message, patch, |id| {
                    voices.iter().find(|v| v.id == id).map(|v| v.level)
                })
                .to_vec();
            for command in &commands {
                match *command {
                    VoiceCommand::Start { id, steal, .. } => {
                        self.voices.retain(|v| Some(v.id) != steal);
                        self.voices.push(Sounding {
                            id,
                            level: Amplitude::new(1.0).unwrap(),
                        });
                    }
                    VoiceCommand::Cut(id) => self.voices.retain(|v| v.id != id),
                    _ => {}
                }
            }
            commands
        }
        fn note_on(&mut self, channel: u8, key: u8) -> Vec<VoiceCommand> {
            self.note_on_with(channel, key, &One)
        }
        fn note_on_with<P: Patch>(&mut self, channel: u8, key: u8, patch: &P) -> Vec<VoiceCommand> {
            self.send(
                channel,
                ChannelVoice::NoteOn {
                    note: NoteNumber::new(key).unwrap(),
                    velocity: Velocity::CENTER,
                    attribute: Attribute::NoAttributeData,
                },
                patch,
            )
        }
        fn note_off(&mut self, channel: u8, key: u8) -> Vec<VoiceCommand> {
            self.note_off_with(channel, key, &One)
        }
        fn note_off_with<P: Patch>(
            &mut self,
            channel: u8,
            key: u8,
            patch: &P,
        ) -> Vec<VoiceCommand> {
            self.send(
                channel,
                ChannelVoice::NoteOff {
                    note: NoteNumber::new(key).unwrap(),
                    velocity: Velocity::CENTER,
                    attribute: Attribute::NoAttributeData,
                },
                patch,
            )
        }
        fn control_change(&mut self, channel: u8, number: u8, value: u8) -> Vec<VoiceCommand> {
            self.send(
                channel,
                ChannelVoice::ControlChange {
                    controller: ControllerNumber::new(number).unwrap(),
                    value: ControlValue::new(u32::from(value) << 25),
                },
                &One,
            )
        }
        fn end(&mut self, id: VoiceId) {
            self.voices.retain(|v| v.id != id);
        }
    }

    // ---- allocation ---------------------------------------------------

    /// `poly`, `mono` and `legato` differ in the mode alone, `Default` is the
    /// polyphonic one, and a setter changes only its own field. The bend
    /// defaults are General MIDI's (RP-003's 2 semitones) and M2-104 7.4.13's
    /// per-note range has none, and takes M1-100's 48.
    #[test]
    fn the_rules_constructors_differ_in_mode_and_the_setters_in_one_field() {
        assert_eq!(
            VoiceConfig::poly(NonZeroUsize::new(8).unwrap()),
            VoiceConfig::default()
        );
        assert_eq!(
            VoiceConfig::mono(),
            VoiceConfig::poly(VoiceConfig::DEFAULT_POLYPHONY).with_mode(Mode::Mono)
        );
        assert_eq!(VoiceConfig::legato().mode, Mode::Legato);
        assert_eq!(
            VoiceConfig::poly(NonZeroUsize::new(5).unwrap())
                .polyphony
                .get(),
            5
        );
        assert_eq!(VoiceConfig::default().bend_range, Semitones::new(2.0));
        let r = VoiceConfig::default().with_sostenuto(false);
        assert_eq!(
            r,
            VoiceConfig {
                sostenuto: false,
                ..VoiceConfig::default()
            }
        );
    }

    /// Only a note message asks about voices: a controller, a bend and a
    /// pressure never call the lookup.
    #[test]
    fn only_a_note_message_asks_about_voices() {
        let mut core = VoiceAllocator::new(POLY);
        let ch = MidiChannel::new(0).unwrap();
        let never = |_: VoiceId| -> Option<Amplitude> { panic!("asked") };
        core.step(
            ch,
            ChannelVoice::ControlChange {
                controller: ControllerNumber::new(64).unwrap(),
                value: ControlValue::new(1 << 31),
            },
            &One,
            never,
        );
        core.step(
            ch,
            ChannelVoice::PitchBend(BendValue::new(1 << 31)),
            &One,
            never,
        );
        core.step(
            ch,
            ChannelVoice::ChannelPressure(ControlValue::new(1 << 31)),
            &One,
            never,
        );
    }

    /// A voice the lookup no longer knows is gone from the core's table, so its
    /// slot is free again.
    #[test]
    fn a_voice_the_instrument_dropped_frees_its_slot() {
        let mut s = Sim::new(POLY);
        for k in 60..64 {
            s.note_on(0, k);
        }
        s.end(voice_id(1));
        let c = s.note_on(0, 70);
        assert!(
            matches!(c[0], VoiceCommand::Start { steal: None, .. }),
            "{c:?}"
        );
    }

    #[test]
    fn the_oldest_gives_way_when_full() {
        let mut s = Sim::new(POLY);
        for k in 60..64 {
            s.note_on(0, k);
        }
        let c = s.note_on(0, 64);
        assert_eq!(c.len(), 1);
        assert!(matches!(c[0], VoiceCommand::Start { steal: Some(v), .. } if v == voice_id(1)));
    }

    /// A patch that starts `.0` voices for every note.
    struct Layers(u32);
    impl Patch for Layers {
        fn voices(
            &self,
            _: MidiChannel,
            _: NoteNumber,
            _: Velocity,
            spec: &mut dyn FnMut(VoiceSpec),
        ) {
            for tag in 0..self.0 {
                spec(VoiceSpec {
                    group: None,
                    scope: 0,
                    tag,
                });
            }
        }
    }

    /// A strike starts at most `MAX_SPECS` (32) voices, and a patch that asks
    /// for more is cut short, in the order it named them. The figure is this crate's
    /// (the SoundFont 2.04 specification sets no limit on the layers of a note;
    /// the largest note of the TimGM6mb font is 6, measured). A patch of 32
    /// layers is whole.
    #[test]
    fn a_strike_starts_at_most_the_cap_and_a_patch_within_it_is_whole() {
        let rules = POLY.with_polyphony(NonZeroUsize::new(64).unwrap());
        let tags = |c: &[VoiceCommand]| -> Vec<u32> {
            c.iter()
                .filter_map(|c| match c {
                    VoiceCommand::Start { spec, .. } => Some(spec.tag),
                    _ => None,
                })
                .collect()
        };
        let mut s = Sim::new(rules);
        let started = tags(&s.note_on_with(0, 60, &Layers(40)));
        assert_eq!(started, (0..32).collect::<Vec<_>>());
        let mut s = Sim::new(rules);
        let started = tags(&s.note_on_with(0, 60, &Layers(32)));
        assert_eq!(started.len(), 32);
    }

    #[test]
    fn a_released_voice_gives_way_before_a_sounding_one() {
        let mut s = Sim::new(POLY);
        for k in 60..64 {
            s.note_on(0, k);
        }
        s.note_off(0, 63);
        let c = s.note_on(0, 64);
        assert!(
            matches!(c[0], VoiceCommand::Start { steal: Some(v), .. } if v == voice_id(4)),
            "{c:?}"
        );
    }

    #[test]
    fn never_drops_the_note_and_disturbs_nothing() {
        let mut s = Sim::new(POLY.with_steal(Steal::Never));
        for k in 60..64 {
            s.note_on(0, k);
        }
        assert!(s.note_on(0, 64).is_empty());
        assert_eq!(s.voices.len(), 4);
    }

    #[test]
    fn each_order_picks_its_voice() {
        for (order, want) in [
            (Order::Oldest, 1),
            (Order::Newest, 4),
            (Order::HighestNote, 4),
            (Order::LowestNote, 1),
        ] {
            let mut s = Sim::new(POLY.with_steal(Steal::By(order)));
            for k in 60..64 {
                s.note_on(0, k);
            }
            let c = s.note_on(0, 70);
            assert!(
                matches!(c[0], VoiceCommand::Start { steal: Some(v), .. } if v == voice_id(want)),
                "{order:?} {c:?}"
            );
        }
        // Quietest: the voice with the lowest level; among released ones too.
        let mut s = Sim::new(POLY.with_steal(Steal::By(Order::Quietest)));
        for k in 60..64 {
            s.note_on(0, k);
        }
        s.voices[2].level = Amplitude::new(0.1).unwrap();
        let c = s.note_on(0, 70);
        assert!(
            matches!(c[0], VoiceCommand::Start { steal: Some(v), .. } if v == voice_id(3)),
            "{c:?}"
        );
        let mut s = Sim::new(POLY);
        for k in 60..64 {
            s.note_on(0, k);
        }
        s.note_off(0, 60);
        s.note_off(0, 62);
        s.voices[2].level = Amplitude::new(0.1).unwrap();
        let c = s.note_on(0, 70);
        assert!(
            matches!(c[0], VoiceCommand::Start { steal: Some(v), .. } if v == voice_id(3)),
            "the quieter of the released ones: {c:?}"
        );
    }

    /// A strike never takes a voice it started itself: at a full pool a pair
    /// whose first voice took the last slot drops its second.
    #[test]
    fn a_strike_does_not_steal_its_own_voices() {
        let mut s = Sim::new(POLY.with_polyphony(NonZeroUsize::new(3).unwrap()));
        s.note_on(0, 60);
        s.note_on(0, 62);
        let c = s.note_on_with(0, 64, &Pair { group: 0, scope: 0 });
        let starts: Vec<_> = c
            .iter()
            .filter_map(|x| match x {
                VoiceCommand::Start { steal, .. } => Some(*steal),
                _ => None,
            })
            .collect();
        assert_eq!(starts, [None, Some(voice_id(1))], "{c:?}");
        assert!(
            s.voices.iter().any(|v| v.id == voice_id(4)),
            "the first layer lives"
        );
    }

    // ---- repeated keys and layers --------------------------------------

    #[test]
    fn replace_releases_the_earlier_strike_and_layer_keeps_it() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        let c = s.note_on(0, 60);
        assert_eq!(c[0], release(1));
        assert!(matches!(c[1], VoiceCommand::Start { steal: None, .. }));
        let mut s = Sim::new(POLY.with_retrigger(Retrigger::Layer));
        s.note_on(0, 60);
        let c = s.note_on(0, 60);
        assert_eq!(c.len(), 1);
        assert!(matches!(c[0], VoiceCommand::Start { .. }));
        // A note-off each then ends the two strikes, the oldest first.
        assert_eq!(s.note_off(0, 60), [release(1)]);
        assert_eq!(s.note_off(0, 60), [release(2)]);
    }

    #[test]
    fn a_note_is_as_many_voices_as_the_patch_says() {
        let mut s = Sim::new(POLY);
        let c = s.note_on_with(0, 60, &Pair { group: 0, scope: 0 });
        assert_eq!(c.len(), 2);
        assert_eq!(s.note_off(0, 60).len(), 2);
    }

    // ---- exclusive groups (SF2 2.04 section 8.1.2, generator 57) --------

    const EXCLUSIVE: VoiceConfig = POLY
        .with_exclusive_groups(true)
        .with_polyphony(NonZeroUsize::new(8).unwrap());

    /// The scope of an exclusive class is the whole preset (8.1.2, generator
    /// 57, Read): a note of the class ends the sounding notes of that class
    /// in the same preset, whichever channel plays them. Two channels playing
    /// one preset share it.
    #[test]
    fn an_exclusive_group_ends_its_scopes_others_on_any_channel() {
        let mut s = Sim::new(EXCLUSIVE);
        s.note_on_with(1, 60, &Grouped { scope: 5 });
        let c = s.note_on_with(0, 62, &Grouped { scope: 5 });
        assert_eq!(c[0], VoiceCommand::Damp(voice_id(1)), "{c:?}");
    }

    /// The same group number in another preset is another group.
    #[test]
    fn a_group_number_means_nothing_across_scopes() {
        let mut s = Sim::new(EXCLUSIVE);
        s.note_on_with(0, 60, &Grouped { scope: 5 });
        let c = s.note_on_with(0, 62, &Grouped { scope: 6 });
        assert!(
            !c.iter().any(|x| matches!(x, VoiceCommand::Damp(_))),
            "{c:?}"
        );
    }

    /// The voices one strike starts (a stereo pair, both of one class) do not
    /// end each other; the next strike ends both.
    #[test]
    fn the_voices_of_one_strike_do_not_end_each_other() {
        let mut s = Sim::new(EXCLUSIVE);
        let pair = Pair { group: 7, scope: 5 };
        let c = s.note_on_with(0, 60, &pair);
        assert!(
            !c.iter().any(|x| matches!(x, VoiceCommand::Damp(_))),
            "{c:?}"
        );
        assert_eq!(s.voices.len(), 2);
        let c = s.note_on_with(0, 62, &pair);
        let damps: Vec<_> = c
            .iter()
            .filter(|x| matches!(x, VoiceCommand::Damp(_)))
            .collect();
        assert_eq!(damps.len(), 2, "{c:?}");
        // A damp is a release, not a cut: all four voices still exist.
        assert_eq!(s.voices.len(), 4);
        // Told once: a third strike damps only the second's pair.
        let c = s.note_on_with(0, 64, &pair);
        let damps: Vec<_> = c
            .iter()
            .filter(|x| matches!(x, VoiceCommand::Damp(_)))
            .collect();
        assert_eq!(damps.len(), 2, "{c:?}");
    }

    // ---- pedals, panics, reset ------------------------------------------

    /// MIDI 1.0 Detailed Specification, Damper Pedal: down from 64; per channel.
    #[test]
    fn the_pedal_holds_until_it_comes_up() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 64, 127);
        s.note_on(0, 60);
        assert!(s.note_off(0, 60).is_empty());
        assert_eq!(s.core.phase(voice_id(1)), Some(Phase::Pedal));
        assert_eq!(s.control_change(0, 64, 0), [release(1)]);
        // Another channel's pedal holds nothing.
        let mut s = Sim::new(POLY);
        s.control_change(1, 64, 127);
        s.note_on(0, 60);
        assert_eq!(s.note_off(0, 60), [release(1)]);
    }

    /// All Notes Off respects the pedal; All Sound Off does not.
    #[test]
    fn all_notes_off_respects_the_pedal_and_all_sound_off_does_not() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 64, 127);
        s.note_on(0, 60);
        s.note_on(0, 62);
        s.note_off(0, 62);
        assert!(s.control_change(0, 123, 0).is_empty(), "the pedal keeps it");
        assert_eq!(
            s.control_change(0, 120, 0),
            [
                VoiceCommand::Cut(voice_id(1)),
                VoiceCommand::Cut(voice_id(2))
            ]
        );
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        assert_eq!(s.control_change(0, 123, 0), [release(1)]);
    }

    /// The mode messages, CC 124 to 127, also do All Notes Off (MIDI 1.0
    /// Detailed Specification, Channel Mode Messages); the mode they name is `VoiceConfig`'.
    #[test]
    fn the_mode_messages_also_release_what_a_pedal_keeps() {
        for n in 124..=127 {
            // A Mono Mode On is read with M = 1 alone (GM2 section 2.5).
            let value = u8::from(n == 126);
            let mut s = Sim::new(POLY);
            s.note_on(0, 60);
            assert_eq!(s.control_change(0, n, value), [release(1)], "CC {n}");
            let mut s = Sim::new(POLY);
            s.control_change(0, 64, 127);
            s.note_on(0, 60);
            assert!(
                s.control_change(0, n, value).is_empty(),
                "CC {n} with the pedal down"
            );
        }
    }

    /// RP-015: Reset All Controllers puts the pedals up, so a note either kept goes.
    #[test]
    fn reset_all_controllers_lifts_the_pedal() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 64, 127);
        s.note_on(0, 60);
        s.note_off(0, 60);
        assert_eq!(
            s.control_change(0, 121, 0),
            [
                release(1),
                VoiceCommand::Retune {
                    channel: MidiChannel::new(0).unwrap(),
                    bend: Semitones::new(0.0)
                }
            ]
        );
        s.note_on(0, 62);
        assert_eq!(s.note_off(0, 62), [release(2)], "the pedal is up now");
        // The sostenuto pedal goes up too: a note it holds is released.
        s.note_on(0, 64);
        s.control_change(0, 66, 127);
        assert_eq!(s.note_off(0, 64), []);
        let reset = s.control_change(0, 121, 0);
        assert!(reset.contains(&release(3)), "{reset:?}");
    }

    #[test]
    fn sostenuto_holds_what_sounds_when_it_goes_down() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        s.control_change(0, 66, 127);
        s.note_on(0, 62);
        assert!(s.note_off(0, 60).is_empty());
        assert_eq!(s.note_off(0, 62), [release(2)], "struck after the pedal");
        assert_eq!(s.control_change(0, 66, 0), [release(1)]);
        let mut s = Sim::new(POLY.with_sostenuto(false));
        s.note_on(0, 60);
        s.control_change(0, 66, 127);
        assert_eq!(s.note_off(0, 60), [release(1)]);
    }

    /// GM2 section 3.3.7: with re-damper, the damper pressed after the Note
    /// Off takes the releasing voice again; without it, and on a Rhythm
    /// Channel, the press leaves it to its release.
    ///
    /// Spec: gm2/rx/re-damper
    #[test]
    fn a_damper_pressed_after_the_release_catches_the_voice_with_redamper() {
        let mut s = Sim::new(POLY.with_redamper(true));
        s.note_on(0, 60);
        assert_eq!(s.note_off(0, 60), [release(1)]);
        assert_eq!(
            s.control_change(0, 64, 127),
            [VoiceCommand::Recapture(voice_id(1))]
        );
        assert_eq!(s.control_change(0, 64, 127), [], "already down");
        assert_eq!(s.control_change(0, 64, 0), [release(1)]);

        let mut plain = Sim::new(POLY);
        plain.note_on(0, 60);
        plain.note_off(0, 60);
        assert_eq!(plain.control_change(0, 64, 127), []);

        let mut s = Sim::new(rhythm().with_redamper(true));
        s.note_on_with(9, 60, &DrumSet(60));
        assert_eq!(s.note_off_with(9, 60, &DrumSet(60)), [release(1)]);
        assert_eq!(s.control_change(9, 64, 127), []);
    }

    /// GM2 section 3.3.9: a note the damper keeps has had its Note Off, so a
    /// sostenuto pressed then does not latch it.
    ///
    /// Spec: m1/rx/sostenuto, gm2/rx/sostenuto
    #[test]
    fn sostenuto_does_not_latch_a_note_the_damper_keeps() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        s.control_change(0, 64, 127);
        assert!(s.note_off(0, 60).is_empty());
        s.control_change(0, 66, 127);
        assert_eq!(s.control_change(0, 64, 0), [release(1)]);
    }

    /// GM2 section 3.3.9: the latch is on the change from off to on, so a
    /// repeated value latches no note struck since.
    ///
    /// Spec: m1/rx/sostenuto, gm2/rx/sostenuto
    #[test]
    fn a_repeated_sostenuto_value_latches_no_later_note() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        s.control_change(0, 66, 127);
        s.note_on(0, 62);
        s.control_change(0, 66, 100);
        assert_eq!(s.note_off(0, 62), [release(2)]);
    }

    /// The release carries the note-off's velocity, also when a pedal lets it
    /// through later; a panic or a lifted pedal with none to carry sends the
    /// neutral one.
    #[test]
    fn a_release_carries_its_velocity() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        let note_off = |s: &mut Sim, k, velocity| {
            s.send(
                0,
                ChannelVoice::NoteOff {
                    note: NoteNumber::new(k).unwrap(),
                    velocity,
                    attribute: Attribute::NoAttributeData,
                },
                &One,
            )
        };
        assert_eq!(
            note_off(&mut s, 60, Velocity::new(0x1234)),
            [VoiceCommand::Release {
                id: voice_id(1),
                velocity: Velocity::new(0x1234)
            }]
        );
        let mut s = Sim::new(POLY);
        s.control_change(0, 64, 127);
        s.note_on(0, 60);
        note_off(&mut s, 60, Velocity::new(0x4321));
        assert_eq!(
            s.control_change(0, 64, 0),
            [VoiceCommand::Release {
                id: voice_id(1),
                velocity: Velocity::new(0x4321)
            }]
        );
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        assert_eq!(s.control_change(0, 123, 0), [release(1)]);
    }

    // ---- velocity zero ---------------------------------------------------

    /// A MIDI 1.0 Note On at velocity 0 is a Note Off (MIDI 1.0 Detailed
    /// Specification; `ChannelVoice::from` makes it one); a MIDI 2.0 Note On at velocity 0
    /// is a Note On (M2-104 section 7.4.2), played as quietly as there is.
    #[test]
    fn velocity_zero_is_an_off_in_midi1_and_an_on_in_midi2() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        let one = ChannelVoice::try_from(Midi1::NoteOn {
            note: NoteNumber::new(60).unwrap(),
            velocity: U7::MIN,
        })
        .unwrap();
        assert!(matches!(one, ChannelVoice::NoteOff { .. }));
        assert_eq!(s.send(0, one, &One), [release(1)]);
        let two = ChannelVoice::NoteOn {
            note: NoteNumber::new(62).unwrap(),
            velocity: Velocity::MIN,
            attribute: Attribute::NoAttributeData,
        };
        let c = s.send(0, two, &One);
        assert!(
            matches!(c[..], [VoiceCommand::Start { velocity, .. }] if velocity == Velocity::new(1)),
            "{c:?}"
        );
    }

    // ---- mono and legato ---------------------------------------------------

    /// One voice a channel: a second channel's note does not take the first's.
    #[test]
    fn mono_is_one_voice_for_each_channel() {
        let mut s = Sim::new(MONO);
        s.note_on(0, 60);
        let other = s.note_on(1, 64);
        assert!(
            matches!(other[..], [VoiceCommand::Start { steal: None, .. }]),
            "{other:?}"
        );
        let again = s.note_on(0, 62);
        assert!(
            matches!(again[..], [VoiceCommand::Start { steal: Some(v), .. }] if v == voice_id(1)),
            "taken over in place, no release before: {again:?}"
        );
        // Channel 0's old key is gone from its stack: its note-off is nothing.
        assert!(s.note_off(0, 60).is_empty());
        assert_eq!(s.note_off(1, 64), [release(2)]);
    }

    /// A released tail is the channel's voice too: the next note cuts it.
    #[test]
    fn mono_takes_over_a_released_tail() {
        let mut s = Sim::new(MONO);
        s.note_on(0, 60);
        s.note_off(0, 60);
        let c = s.note_on(0, 62);
        assert!(
            matches!(c[..], [VoiceCommand::Start { steal: Some(v), .. }] if v == voice_id(1)),
            "{c:?}"
        );
    }

    fn starts(c: &[VoiceCommand]) -> Vec<(u64, Option<u64>, u32)> {
        c.iter()
            .filter_map(|x| match x {
                VoiceCommand::Start {
                    id, steal, spec, ..
                } => Some((id.0, steal.map(|v| v.0), spec.tag)),
                _ => None,
            })
            .collect()
    }

    /// A two-layer mono note: the first key starts both layers; the second
    /// takes each over by its tag, in place, with no stray release.
    #[test]
    fn two_layer_mono_takes_over_layer_by_layer() {
        let p = Pair { group: 0, scope: 0 };
        let mut s = Sim::new(MONO);
        let first = s.note_on_with(0, 60, &p);
        assert_eq!(starts(&first), [(1, None, 0), (2, None, 1)], "{first:?}");
        assert_eq!(first.len(), 2);
        let second = s.note_on_with(0, 62, &p);
        assert_eq!(
            starts(&second),
            [(3, Some(1), 0), (4, Some(2), 1)],
            "{second:?}"
        );
        assert_eq!(
            second.len(),
            2,
            "no release of a voice about to be taken over"
        );
        assert_eq!(s.voices.len(), 2);
    }

    /// A two-layer legato note: the first key starts both layers; the second
    /// moves each by its tag, once.
    #[test]
    fn two_layer_legato_moves_each_layer_once() {
        let p = Pair { group: 0, scope: 0 };
        let mut s = Sim::new(LEGATO);
        let first = s.note_on_with(0, 60, &p);
        assert_eq!(starts(&first), [(1, None, 0), (2, None, 1)], "{first:?}");
        assert_eq!(first.len(), 2, "no retarget of the fresh voices");
        let second = s.note_on_with(0, 62, &p);
        assert_eq!(
            second,
            [
                VoiceCommand::Retarget {
                    id: voice_id(1),
                    key: NoteNumber::new(62).unwrap(),
                    tune: Semitones::new(0.0),
                    velocity: Velocity::CENTER,
                    glide: None,
                },
                VoiceCommand::Retarget {
                    id: voice_id(2),
                    key: NoteNumber::new(62).unwrap(),
                    tune: Semitones::new(0.0),
                    velocity: Velocity::CENTER,
                    glide: None,
                },
            ]
        );
    }

    /// A layer the new key lacks is let go, and one it adds starts.
    #[test]
    fn mono_layers_follow_the_key() {
        struct Lower;
        impl Patch for Lower {
            fn voices(
                &self,
                _: MidiChannel,
                k: NoteNumber,
                _: Velocity,
                spec: &mut dyn FnMut(VoiceSpec),
            ) {
                spec(VoiceSpec {
                    group: None,
                    scope: 0,
                    tag: 0,
                });
                if k.get() < 61 {
                    spec(VoiceSpec {
                        group: None,
                        scope: 0,
                        tag: 1,
                    });
                }
            }
        }
        let mut s = Sim::new(LEGATO);
        let a = s.note_on_with(0, 60, &Lower);
        assert_eq!(a.len(), 2);
        let b = s.note_on_with(0, 62, &Lower);
        assert_eq!(
            b,
            [
                VoiceCommand::Retarget {
                    id: voice_id(1),
                    key: NoteNumber::new(62).unwrap(),
                    tune: Semitones::new(0.0),
                    velocity: Velocity::CENTER,
                    glide: None,
                },
                release(2)
            ]
        );
    }

    /// The layer a key keeps is taken over by tag, not by position: a patch
    /// whose upper key lacks layer 0 leaves layer 1's voice to layer 1.
    #[test]
    fn a_layer_is_taken_over_by_its_tag() {
        struct Upper;
        impl Patch for Upper {
            fn voices(
                &self,
                _: MidiChannel,
                k: NoteNumber,
                _: Velocity,
                spec: &mut dyn FnMut(VoiceSpec),
            ) {
                if k.get() < 61 {
                    spec(VoiceSpec {
                        group: None,
                        scope: 0,
                        tag: 0,
                    });
                }
                spec(VoiceSpec {
                    group: None,
                    scope: 0,
                    tag: 1,
                });
            }
        }
        let mut s = Sim::new(MONO);
        s.note_on_with(0, 60, &Upper);
        let c = s.note_on_with(0, 62, &Upper);
        assert_eq!(starts(&c), [(3, Some(2), 1)], "{c:?}");
        assert!(c.contains(&release(1)), "{c:?}");
    }

    /// Last-note priority with a stack of the keys that are down (this crate's rule; MIDI 1.0
    /// does not say): letting go the sounding key returns to the most recent
    /// one that is down, a mono instrument restarting there.
    #[test]
    fn mono_returns_to_the_most_recent_key_that_is_down() {
        let mut s = Sim::new(MONO);
        s.note_on(0, 60);
        s.note_on(0, 64);
        let back = s.note_off(0, 64);
        assert_eq!(back.len(), 1, "{back:?}");
        assert!(
            matches!(back[0], VoiceCommand::Start { key: k, steal: Some(v), .. } if k == NoteNumber::new(60).unwrap() && v == voice_id(2)),
            "{back:?}"
        );
        // 60 is the last one down: letting it go releases.
        assert_eq!(s.note_off(0, 60), [release(3)]);
    }

    /// Legato returns by moving the voice, with that key's own velocity.
    #[test]
    fn legato_returns_without_an_attack() {
        let mut s = Sim::new(LEGATO);
        s.send(
            0,
            ChannelVoice::NoteOn {
                note: NoteNumber::new(60).unwrap(),
                velocity: Velocity::new(0x3000),
                attribute: Attribute::NoAttributeData,
            },
            &One,
        );
        s.note_on(0, 64);
        assert_eq!(
            s.note_off(0, 64),
            [VoiceCommand::Retarget {
                id: voice_id(1),
                key: NoteNumber::new(60).unwrap(),
                tune: Semitones::new(0.0),
                velocity: Velocity::new(0x3000),
                glide: None,
            }]
        );
        assert_eq!(s.note_off(0, 60), [release(1)]);
    }

    /// A key down under the sounding one is let go with no sound change, and
    /// the sounding one's release then releases.
    #[test]
    fn a_key_under_the_top_is_let_go_silently() {
        let mut s = Sim::new(LEGATO);
        s.note_on(0, 60);
        s.note_on(0, 64);
        assert!(s.note_off(0, 60).is_empty());
        assert_eq!(s.note_off(0, 64), [release(1)]);
    }

    /// With the pedal down the last release holds.
    #[test]
    fn mono_obeys_the_pedal_when_the_last_key_goes() {
        let mut s = Sim::new(MONO);
        s.control_change(0, 64, 127);
        s.note_on(0, 60);
        assert!(s.note_off(0, 60).is_empty());
        assert_eq!(s.control_change(0, 64, 0), [release(1)]);
    }

    /// CC 120 and 123 to 127 forget the keys that are down, as does `reset`.
    #[test]
    fn the_panics_and_reset_forget_the_keys_that_are_down() {
        for n in [120, 123, 124, 125, 126, 127] {
            let mut s = Sim::new(MONO);
            s.note_on(0, 60);
            s.note_on(0, 64);
            s.control_change(0, n, u8::from(n == 126));
            s.note_on(0, 67);
            // 60 and 64 are forgotten: 67 alone, so its release releases.
            let c = s.note_off(0, 67);
            assert!(
                matches!(c[..], [VoiceCommand::Release { .. }]),
                "CC {n}: {c:?}"
            );
        }
        let mut s = Sim::new(MONO);
        s.note_on(0, 60);
        s.note_on(0, 64);
        s.core.reset();
        s.voices.clear();
        s.note_on(0, 67);
        assert!(matches!(
            s.note_off(0, 67)[..],
            [VoiceCommand::Release { .. }]
        ));
    }

    /// The stack holds `DOWN_KEYS`; past that the oldest is forgotten.
    #[test]
    fn the_key_stack_forgets_its_oldest() {
        let mut s = Sim::new(MONO);
        for k in 40..40 + DOWN_KEYS as u8 + 1 {
            s.note_on(0, k);
        }
        // Letting go down the stack returns each time, until the oldest kept.
        let top = 40 + DOWN_KEYS as u8;
        for k in (41 + 1..=top).rev() {
            let c = s.note_off(0, k);
            assert!(
                matches!(c[..], [VoiceCommand::Start { key: back, .. }] if back == NoteNumber::new(k - 1).unwrap()),
                "{k}: {c:?}"
            );
        }
        // 41 is the oldest kept (40 was dropped): releasing it releases.
        assert!(matches!(
            s.note_off(0, 41)[..],
            [VoiceCommand::Release { .. }]
        ));
    }

    /// A note the core released (Replace) is kept open by nothing: `holds` agrees
    /// with `phase`.
    #[test]
    fn nothing_keeps_a_replaced_note_open() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        s.note_on(0, 60);
        assert_eq!(s.core.phase(voice_id(1)), Some(Phase::Releasing));
        assert_eq!(s.core.holds(voice_id(1)), None);
        assert!(s.core.holds(voice_id(2)).is_some_and(|h| h.is_key_down()));
    }

    /// A voice the instrument ended (a sampler's, at its sample's end) is not
    /// returned to: the return starts a fresh voice, in both mono modes.
    #[test]
    fn a_return_never_names_a_voice_the_instrument_ended() {
        // The sounding voice: legato moved voice 1, mono started voice 2.
        for (rules, sounding) in [(LEGATO, 1), (MONO, 2)] {
            let mut s = Sim::new(rules);
            s.note_on(0, 60);
            s.note_on(0, 64);
            s.end(voice_id(sounding));
            let c = s.note_off(0, 64);
            assert!(
                matches!(c[..], [VoiceCommand::Start { key: k, steal: None, .. }] if k == NoteNumber::new(60).unwrap()),
                "{:?}: {c:?}",
                rules.mode
            );
        }
    }

    /// The rapid termination of an exclusive class is a release of the
    /// instrument's own choosing (SF2 2.04 section 8.1.2, generator 57), told
    /// once: a damped voice counts as released, so a later note-off, pedal or
    /// All Notes Off has nothing to release in it, a panic still cuts it, and
    /// it is the first to give way when the pool is full.
    #[test]
    fn a_damped_voice_counts_as_released_and_is_told_once() {
        let mut s = Sim::new(EXCLUSIVE.with_polyphony(NonZeroUsize::new(2).unwrap()));
        s.note_on_with(0, 60, &Grouped { scope: 5 });
        let c = s.note_on_with(0, 62, &Grouped { scope: 5 });
        assert_eq!(c[0], VoiceCommand::Damp(voice_id(1)), "{c:?}");
        assert!(
            s.note_off(0, 60).is_empty(),
            "a damped voice has nothing left to release"
        );
        let c = s.note_on_with(0, 64, &Grouped { scope: 5 });
        assert_eq!(
            c.iter()
                .filter(|x| matches!(x, VoiceCommand::Damp(_)))
                .count(),
            1,
            "only the second voice is damped now: {c:?}"
        );
        // Full pool (2): the third strike took the first voice's slot (a
        // released one goes first), so the second is damped and the third is
        // down; a fourth takes the second, never the third, which is down.
        let c = s.note_on_with(0, 65, &One);
        assert!(
            c.iter().any(
                |x| matches!(x, VoiceCommand::Start { steal: Some(v), .. } if *v == voice_id(1) || *v == voice_id(2))
            ),
            "a released voice gives way: {c:?}"
        );
        assert!(
            !c.iter().any(
                |x| matches!(x, VoiceCommand::Start { steal: Some(v), .. } if *v == voice_id(3))
            ),
            "the voice that is down stays: {c:?}"
        );
    }

    /// A mono note of an exclusive class ends the others of its class even when
    /// it takes its own channel's voice over in place.
    #[test]
    fn a_mono_takeover_still_ends_its_exclusive_class() {
        let mut s = Sim::new(MONO.with_exclusive_groups(true));
        s.note_on(0, 60);
        s.note_on_with(1, 62, &Grouped { scope: 5 });
        let c = s.note_on_with(0, 64, &Grouped { scope: 5 });
        assert!(c.contains(&VoiceCommand::Damp(voice_id(2))), "{c:?}");
        assert!(
            c.iter().any(
                |x| matches!(x, VoiceCommand::Start { steal: Some(v), .. } if *v == voice_id(1))
            ),
            "the takeover itself is not cut: {c:?}"
        );
    }

    // ---- bends -------------------------------------------------------------

    fn bend(v: u32) -> ChannelVoice {
        ChannelVoice::PitchBend(BendValue::new(v))
    }
    fn retunes(c: &[VoiceCommand]) -> Vec<(u8, f64)> {
        c.iter()
            .filter_map(|x| match x {
                VoiceCommand::Retune { channel, bend } => Some((channel.get(), bend.get())),
                _ => None,
            })
            .collect()
    }
    fn rpn0(range_semitones: f32) -> ChannelVoice {
        ChannelVoice::RegisteredController {
            controller: Rpn::new(U7::MIN, U7::new(0).unwrap()),
            value: ControlValue::new((range_semitones * (1u32 << 25) as f32) as u32),
        }
    }

    /// `forget_notes` ends the notes, pedals and keys that are down and leaves the bends
    /// where the channels put them; `reset` returns those too.
    #[test]
    fn forgetting_the_notes_keeps_the_bends() {
        let mut s = Sim::new(POLY);
        s.send(2, bend(u32::MAX), &One);
        s.note_on(2, 60);
        s.core.forget_notes();
        assert_eq!(
            s.core.channel_pitch(MidiChannel::new(2).unwrap()),
            Semitones::new(2.0)
        );
        assert!(s.core.holds(voice_id(1)).is_none());
        s.core.reset();
        assert_eq!(
            s.core.channel_pitch(MidiChannel::new(2).unwrap()),
            Semitones::new(0.0)
        );
    }

    /// RPN 0 is two fields, semitones then cents (RP-003, M2-115 section 4.1):
    /// 12 semitones 50 cents is a range of 12.5, a full bend up retunes by it,
    /// and the 18 low bits are unused. The fraction is decimal, not Q7.25's
    /// binary one: cents 64 is 0.64, not 0.5.
    #[test]
    fn rpn0_cents_are_hundredths_of_a_semitone() {
        let rpn = |semitones: u32, cents: u32, low: u32| ChannelVoice::RegisteredController {
            controller: Rpn::new(U7::MIN, U7::new(0).unwrap()),
            value: ControlValue::new(semitones << 25 | cents << 18 | low),
        };
        for (semitones, cents, low, want) in [
            (12, 50, 0, 12.5f64),
            (12, 64, 0, 12.64),
            (2, 0, 0, 2.0),
            (0, 99, 0x3_FFFF, 0.99),
        ] {
            let mut s = Sim::new(POLY);
            s.send(1, rpn(semitones, cents, low), &One);
            let up = s.send(1, bend(u32::MAX), &One);
            assert!((retunes(&up)[0].1 - want).abs() < 1e-12, "{up:?} {want}");
            assert_eq!(
                s.core.channel_pitch(MidiChannel::new(1).unwrap()),
                Semitones::new(retunes(&up)[0].1)
            );
        }
    }

    fn relative(rpn: u8, delta: i32) -> ChannelVoice {
        ChannelVoice::RelativeRegisteredController {
            controller: Rpn::new(U7::MIN, U7::new(rpn).unwrap()),
            data: delta,
        }
    }

    /// M2-104 section 7.4.8: a Relative Registered Controller adds its two's
    /// complement delta to the value the parameter holds. RPN 0 holds 2
    /// semitones until told otherwise, its semitones field is the top 7 bits,
    /// so `+3 << 25` makes 5 and `-1 << 25` of that makes 4.
    #[test]
    fn a_relative_registered_controller_adds_to_the_stored_value() {
        let mut s = Sim::new(POLY);
        s.send(1, relative(0, 3 << 25), &One);
        let up = s.send(1, bend(u32::MAX), &One);
        assert_eq!(retunes(&up)[0].1, 5.0, "{up:?}");
        s.send(1, relative(0, -(1 << 25)), &One);
        let up = s.send(1, bend(u32::MAX), &One);
        assert_eq!(retunes(&up)[0].1, 4.0, "{up:?}");
        // Another channel holds its own.
        let other = s.send(2, bend(u32::MAX), &One);
        assert_eq!(retunes(&other)[0].1, 2.0);
    }

    /// The spec is silent at the ends of the range; this core saturates: a
    /// delta past the top of the 32-bit word stays at the top (RPN 2, coarse
    /// tuning, is the MSB centred at 64: its top is +63 semitones) and one
    /// below zero stays at zero (-64).
    #[test]
    fn a_relative_delta_saturates_at_the_ends_of_the_word() {
        let mut s = Sim::new(POLY);
        s.send(0, relative(2, i32::MAX), &One);
        s.send(0, relative(2, i32::MAX), &One);
        assert_eq!(
            s.core
                .channel(MidiChannel::new(0).unwrap())
                .registered_data(Rpn::CHANNEL_COARSE_TUNING),
            Some(DataEntry::new(U7::new(127).unwrap(), U7::new(0).unwrap()))
        );
        s.send(0, relative(2, i32::MIN), &One);
        s.send(0, relative(2, i32::MIN), &One);
        s.send(0, relative(2, i32::MIN), &One);
        assert_eq!(
            s.core
                .channel(MidiChannel::new(0).unwrap())
                .registered_data(Rpn::CHANNEL_COARSE_TUNING),
            Some(DataEntry::new(U7::new(0).unwrap(), U7::new(0).unwrap()))
        );
    }

    /// A parameter the channel does not hold has no value to add to, and a
    /// Relative Assignable Controller has no target here: neither does anything.
    #[test]
    fn a_relative_controller_with_nothing_to_change_is_ignored() {
        let mut s = Sim::new(POLY);
        assert!(s.send(0, relative(9, 1 << 25), &One).is_empty());
        let nrpn = ChannelVoice::RelativeAssignableController {
            controller: Nrpn::new(U7::MIN, U7::MIN),
            data: 1 << 25,
        };
        assert!(s.send(0, nrpn, &One).is_empty());
    }

    /// MIDI 1.0 Pitch Bend: the wheel is a channel's, and full travel
    /// spans the sensitivity, 2 semitones until RPN 0 says otherwise.
    #[test]
    fn a_bend_is_the_channels_and_spans_its_sensitivity() {
        let mut s = Sim::new(POLY);
        let up = s.send(3, bend(u32::MAX), &One);
        assert_eq!(retunes(&up).len(), 1);
        assert_eq!(retunes(&up)[0].0, 3);
        assert_eq!(retunes(&up)[0].1, 2.0, "{up:?}");
        let down = s.send(3, bend(0), &One);
        assert_eq!(retunes(&down)[0].1, -2.0);
        assert_eq!(retunes(&s.send(3, bend(1 << 31), &One)), [(3, 0.0)]);
    }

    #[test]
    fn rpn_0_changes_the_range_and_the_pitch_with_it() {
        let mut s = Sim::new(POLY);
        s.send(0, bend(u32::MAX), &One);
        let c = s.send(0, rpn0(12.0), &One);
        assert_eq!(retunes(&c)[0].1, 12.0, "{c:?}");
        let other = s.send(1, bend(u32::MAX), &One);
        assert_eq!(retunes(&other)[0].1, 2.0, "channel 1 keeps its range");
    }

    /// Reset All Controllers centres the wheel and leaves the sensitivity
    /// (RP-015).
    #[test]
    fn reset_centres_the_wheel_and_keeps_the_range() {
        let mut s = Sim::new(POLY);
        s.send(0, rpn0(12.0), &One);
        s.send(0, bend(u32::MAX), &One);
        assert_eq!(retunes(&s.control_change(0, 121, 0)), [(0, 0.0)]);
        let again = s.send(0, bend(u32::MAX), &One);
        assert_eq!(retunes(&again)[0].1, 12.0);
    }

    /// A channel's wheel and sensitivity are its own: whatever the instrument
    /// sums over them (a zone's manager bend, which an MPE receiver copies
    /// onto each member channel) arrives as that channel's own message.
    #[test]
    fn a_bend_and_its_range_move_only_their_own_channel() {
        let mut s = Sim::new(POLY);
        s.send(0, bend(u32::MAX), &One);
        let c = s.send(2, bend(0x4000_0000), &One);
        assert_eq!(retunes(&c), [(2, -1.0)]);
        let c = s.send(0, rpn0(12.0), &One);
        assert_eq!(retunes(&c), [(0, 12.0)]);
        assert_eq!(retunes(&s.control_change(1, 121, 0)), [(1, 0.0)]);
    }

    /// `reset` returns the wheels and the sensitivities to the rules' own.
    #[test]
    fn reset_forgets_the_bends() {
        let mut s = Sim::new(POLY);
        s.send(0, rpn0(12.0), &One);
        s.send(0, bend(u32::MAX), &One);
        s.core.reset();
        let c = s.send(0, bend(u32::MAX), &One);
        assert_eq!(retunes(&c)[0].1, 2.0);
    }

    // ---- a pedal or a panic is its channel's ----------------------------------

    /// A pedal holds the notes of its own channel and no other: the zone-wide
    /// reach of a Manager Channel's pedal (M1-100 section 2.3.1) is the MPE
    /// receiver's, which sends it on every channel of the zone.
    #[test]
    fn a_pedal_holds_its_own_channels_notes_only() {
        let mut s = Sim::new(POLY);
        s.note_on(1, 60);
        s.note_on(2, 64);
        s.control_change(0, 64, 127);
        assert_eq!(s.note_off(1, 60), [release(1)]);
        s.control_change(1, 64, 127);
        assert!(
            s.note_off(2, 64).len() == 1,
            "channel 1's pedal is not channel 2's"
        );
    }

    /// All Notes Off releases the notes of its own channel.
    #[test]
    fn all_notes_off_releases_its_own_channels_notes_only() {
        let mut s = Sim::new(POLY);
        s.note_on(1, 60);
        s.note_on(2, 64);
        s.note_on(3, 67);
        assert_eq!(s.control_change(2, 123, 0), [release(2)]);
        assert_eq!(s.control_change(0, 123, 0), []);
    }

    /// Reset All Controllers puts its own channel's pedal up and no other's.
    #[test]
    fn reset_all_controllers_lifts_its_own_channels_pedal_only() {
        let mut s = Sim::new(POLY);
        s.note_on(1, 60);
        s.note_on(2, 62);
        s.control_change(1, 64, 127);
        s.control_change(2, 64, 127);
        s.note_off(1, 60);
        s.note_off(2, 62);
        let c = s.control_change(1, 121, 0);
        assert!(c.contains(&release(1)), "{c:?}");
        assert!(!c.contains(&release(2)), "{c:?}");
    }

    // ---- liveness and cost -----------------------------------------------

    /// Liveness is read when a note starts: a voice that ended is forgotten
    /// then, its slot is free for the new note, and a command that named it
    /// in between was for a voice the instrument no longer has.
    #[test]
    fn a_voice_that_ended_is_forgotten_when_the_next_note_starts() {
        let mut s = Sim::new(POLY);
        for k in 60..64 {
            s.note_on(0, k);
        }
        s.note_off(0, 60);
        s.end(voice_id(1));
        // A pedal lifting still names nothing it should not: 1 is already released.
        let c = s.note_on(0, 64);
        assert!(
            matches!(c[0], VoiceCommand::Start { steal: None, .. }),
            "{c:?}"
        );
        assert!(
            s.note_off(0, 60).is_empty(),
            "nothing left of the ended voice"
        );
    }

    /// The core allocates nothing after `new`: its tables never outgrow their
    /// capacity.
    #[test]
    fn step_never_grows_its_tables() {
        let mut s = Sim::new(POLY);
        let (n, o, r) = (
            s.core.notes.capacity(),
            s.core.out.capacity(),
            s.core.retired.capacity(),
        );
        for i in 0..200u8 {
            s.note_on(i % 2, 40 + i % 30);
            if i % 3 == 0 {
                s.note_off(i % 2, 40 + (i + 5) % 30);
            }
            if i % 7 == 0 {
                s.control_change(i % 2, 123, 0);
            }
            if i % 11 == 0 {
                s.control_change(i % 2, 64, 127 * (i % 2));
            }
        }
        assert_eq!(
            (
                s.core.notes.capacity(),
                s.core.out.capacity(),
                s.core.retired.capacity()
            ),
            (n, o, r)
        );
    }

    /// Every note has a per-note id of its own, above the ids a (channel,
    /// note) pair names: two notes on one number differ, and a reset reuses
    /// none.
    #[test]
    fn every_note_takes_a_per_note_id_of_its_own() {
        let mut s = Sim::new(POLY);
        let mut seen = Vec::new();
        for i in 0..300u32 {
            if i == 150 {
                s.core.reset();
            }
            s.note_on(0, 60);
            let newest = s.core.notes.iter().max_by_key(|n| n.id).unwrap().note;
            assert!(newest > NoteId::MAX_CHANNEL_NOTE);
            assert!(!seen.contains(&newest), "strike {i}");
            seen.push(newest);
        }
    }

    // ---- per-note controllers (M2-104 section 7.4) ----------------------

    /// 60.0 as a Registered Per-Note Controller #3 word (Q7.25).
    const PITCH_60: u32 = 60 << 25;

    fn per_note_controller(
        s: &mut Sim,
        c: u8,
        k: u8,
        controller: RegisteredPerNoteController,
        value: u32,
    ) {
        let commands = s.send(
            c,
            ChannelVoice::RegisteredPerNoteController {
                note: NoteNumber::new(k).unwrap(),
                controller: MaybeReserved::Value(controller),
                value: ControlValue::new(value),
            },
            &One,
        );
        assert!(
            commands
                .iter()
                .all(|c| matches!(c, VoiceCommand::Control { .. }))
        );
    }

    fn per_note_bend(s: &mut Sim, c: u8, k: u8, value: u32) -> Vec<VoiceCommand> {
        s.send(
            c,
            ChannelVoice::PerNotePitchBend {
                note: NoteNumber::new(k).unwrap(),
                value: BendValue::new(value),
            },
            &One,
        )
    }

    fn management(s: &mut Sim, c: u8, k: u8, management: PerNoteManagement) -> Vec<VoiceCommand> {
        s.send(
            c,
            ChannelVoice::PerNoteManagement {
                note: NoteNumber::new(k).unwrap(),
                management,
            },
            &One,
        )
    }

    /// GM2 sections 3.5.6 and 3.5.7: Mono Mode On with one channel makes the
    /// channel monophonic and Poly Mode On polyphonic again; another M is a
    /// mode GM2 does not ask for, and is ignored.
    ///
    /// Spec: gm2/rx/mono-poly-messages
    #[test]
    fn mono_and_poly_mode_on_switch_the_channels_mode() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 126, 1);
        s.note_on(0, 60);
        s.note_on(0, 62);
        assert_eq!(s.core.notes.len(), 1, "one note on a Mono channel");
        s.note_on(1, 60);
        s.note_on(1, 62);
        assert_eq!(s.core.notes.len(), 3, "another channel is still Poly");
        s.control_change(0, 127, 0);
        s.core.forget_notes();
        s.note_on(0, 60);
        s.note_on(0, 62);
        assert_eq!(s.core.notes.len(), 2, "Poly again");
        s.core.forget_notes();
        s.control_change(0, 126, 4);
        s.note_on(0, 60);
        s.note_on(0, 62);
        assert_eq!(s.core.notes.len(), 2);
    }

    /// The mode a Mode message set is channel state: the chase carries it, and
    /// a reset returns the rules' own.
    #[test]
    fn a_channels_mode_is_chased_and_reset() {
        let mut a = Sim::new(POLY);
        a.control_change(0, 126, 1);
        let mut messages = Vec::new();
        a.core.chase(Group::MIN, |u| messages.push(u));
        let mut b = Sim::new(POLY);
        for ump in messages {
            let Ok(Message::Midi2ChannelVoice(address, voice)) = ump.decode() else {
                panic!("MIDI 2.0 voice: {ump:?}");
            };
            b.send(address.channel.get(), voice, &One);
        }
        b.note_on(0, 60);
        b.note_on(0, 62);
        assert_eq!(b.core.notes.len(), 1);
        b.core.reset();
        b.note_on(0, 60);
        b.note_on(0, 62);
        assert_eq!(b.core.notes.len(), 2);
    }

    /// RP-018: a step moves the parameter the channel keeps, and the sounding
    /// pitch follows. Control Change 96 alone does nothing.
    ///
    /// Spec: rp-018/rx/increment-and-decrement, mts/rx/program-step
    #[test]
    fn a_data_step_moves_the_parameter_it_names() {
        let channel = MidiChannel::MIN;
        let mut s = Sim::new(POLY);
        s.control_change(0, 96, 0);
        s.core
            .step_parameter(channel, Rpn::PITCH_BEND_SENSITIVITY, DataStep::Increment);
        s.send(0, ChannelVoice::PitchBend(BendValue::MAX), &One);
        let pitch = s.core.channel_pitch(channel).get();
        assert!((pitch - 2.01).abs() < 1e-9, "{pitch}");
        s.core
            .step_parameter(channel, Rpn::TUNING_PROGRAM_SELECT, DataStep::Increment);
        assert_eq!(
            s.core.channel(channel).tuning_program(),
            U7::new(1).unwrap()
        );
    }

    /// A per-note value that a full table pushes out is a loss the allocator
    /// reports.
    #[test]
    fn a_per_note_value_pushed_out_is_counted() {
        let mut s = Sim::new(POLY);
        for controller in 0..=NOTE_CONTROLS as u8 {
            assert_eq!(s.core.losses(), Losses::ZERO);
            s.send(
                0,
                ChannelVoice::AssignablePerNoteController {
                    note: NoteNumber::new(60).unwrap(),
                    controller,
                    value: ControlValue::MAX,
                },
                &One,
            );
        }
        assert_eq!(s.core.losses(), Losses::evicted(1));
    }

    /// M2-104 section 7.4.15: a Per-Note Pitch Bend is an offset from the
    /// pitch the key is tuned to, and follows a later tuning.
    ///
    /// Spec: m2-104/rx/pitch-offsets
    #[test]
    fn a_per_note_bend_is_added_to_the_keys_tuning() {
        let pitches = |c: &[VoiceCommand]| -> Vec<f64> {
            c.iter()
                .filter_map(|c| match c {
                    VoiceCommand::Control {
                        control: NoteControl::Pitch(p),
                        ..
                    } => Some(p.note_number().get()),
                    _ => None,
                })
                .collect()
        };
        let table = |pitch: f64| {
            let mut table = KeyTable::equal_temperament();
            table.set(
                NoteNumber::new(60).unwrap(),
                FrequencyData::nearest(Semitones::new(pitch)),
            );
            table
        };
        let mut s = Sim::new(POLY);
        s.core.store_tuning(U7::MIN, U7::MIN, table(60.5)).unwrap();
        s.note_on(0, 60);
        // A quarter of the word above centre, of 48 semitones: +24.
        let c = per_note_bend(&mut s, 0, 60, 0xC000_0000);
        assert!((pitches(&c)[0] - 84.5).abs() < 1e-6, "{c:?}");

        let change = KeyChange {
            key: NoteNumber::new(60).unwrap(),
            frequency: FrequencyData::nearest(Semitones::new(59.75)),
        };
        let mut changes = KeyChanges::new();
        changes.push_within_capacity(change).unwrap();
        let note_change = TuningNow::NoteChange {
            program: U7::MIN,
            changes,
        };
        let c = s
            .core
            .apply_universal(Addressed {
                device_id: Recipient::AllCall,
                message: Universal::RealTime(universal::RealTime::MidiTuningStandard(note_change)),
            })
            .to_vec();
        assert!((pitches(&c)[0] - 83.75).abs() < 1e-6, "{c:?}");
    }

    /// M2-104 section 7.4.15.2 and Appendix C.3 (Method 1): Per-Note
    /// Management, then PNCC#3 Set Pitch 60.0, then a Note On sounding at
    /// pitch 60.0. A
    /// Pitch 7.25 that arrives before its Note On, with no voice to address,
    /// is the state the note starts with: the Note On is followed by the
    /// controller, for the voice it started.
    #[test]
    fn a_pitch_sent_before_its_note_on_is_what_the_note_starts_with() {
        let mut s = Sim::new(POLY);
        management(&mut s, 0, 0, PerNoteManagement::DetachAndReset);
        per_note_controller(
            &mut s,
            0,
            0,
            RegisteredPerNoteController::Pitch7_25,
            PITCH_60,
        );
        let c = s.note_on(0, 0);
        assert!(matches!(c[0], VoiceCommand::Start { .. }), "{c:?}");
        assert_eq!(
            c[1..],
            [VoiceCommand::Control {
                id: voice_id(1),
                control: NoteControl::Pitch(Pitch::from_q7_25(PITCH_60)),
            }]
        );
    }

    fn controlled_voices(c: &[VoiceCommand]) -> Vec<VoiceId> {
        c.iter()
            .filter_map(|c| match c {
                VoiceCommand::Control { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    /// M2-104 section 7.4.15.2: a value is for the note, and a note a patch
    /// makes of several voices is one note: every voice of the strike takes it.
    #[test]
    fn every_voice_of_a_strike_takes_the_per_note_value() {
        let mut s = Sim::new(POLY);
        per_note_controller(
            &mut s,
            0,
            5,
            RegisteredPerNoteController::Pitch7_25,
            PITCH_60,
        );
        let c = s.note_on_with(0, 5, &Pair { group: 0, scope: 0 });
        assert_eq!(
            controlled_voices(&c),
            vec![voice_id(1), voice_id(2)],
            "{c:?}"
        );
    }

    /// A Registered Per-Note Controller number Appendix A reserves (M2-104
    /// §7.4.4) means nothing to a receiver: it moves no note, and a note that
    /// starts after it is told nothing.
    #[test]
    fn a_reserved_per_note_controller_number_moves_no_note() {
        let reserved = |number: u8| {
            let word =
                0x4002_0000 | u32::from(NoteNumber::new(5).unwrap().get()) << 8 | u32::from(number);
            match Ump::masked([word, 1 << 30, 0, 0]).decode() {
                Ok(Message::Midi2ChannelVoice(_, voice)) => voice,
                other => panic!("{other:?}"),
            }
        };
        let mut s = Sim::new(POLY);
        let c = s.note_on(0, 5);
        assert!(matches!(c[0], VoiceCommand::Start { .. }), "{c:?}");
        for number in [0u8, 4, 9, 13, 69, 80, 96, 255] {
            let c = s.send(0, reserved(number), &One);
            assert_eq!(controlled_voices(&c), vec![], "{number}: {c:?}");
        }
        s.note_off(0, 5);
        let c = s.note_on(0, 5);
        assert_eq!(controlled_voices(&c), vec![], "{c:?}");
    }

    /// M2-104 section 7.4.5: only a Detach makes previous notes on the
    /// referenced Note Number stop responding, so until then the tail of the
    /// first strike (released by the second on the same key) follows a value
    /// with the second; after the Detach neither does.
    /// Spec: m2-104/7.4.5#1
    #[test]
    fn a_tail_follows_a_per_note_value_until_a_detach() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 5);
        s.note_on(0, 5);
        assert!(
            s.core
                .phase(voice_id(1))
                .is_some_and(|p| p == Phase::Releasing)
        );
        let c = per_note_bend(&mut s, 0, 5, 0xC000_0000);
        assert_eq!(
            controlled_voices(&c),
            vec![voice_id(1), voice_id(2)],
            "{c:?}"
        );
        management(&mut s, 0, 5, PerNoteManagement::Detach);
        let c = per_note_bend(&mut s, 0, 5, 0x4000_0000);
        assert_eq!(controlled_voices(&c), vec![], "{c:?}");
    }

    /// A voice the instrument freed has ended its note, and the number's room
    /// for responding notes (`LIVE_NOTES`) is not spent on it: a tail still
    /// sounding keeps following the number's values after more strikes than
    /// the bound, as long as the strikes' voices were freed.
    #[test]
    fn freed_voices_leave_room_for_a_tail_that_still_sounds() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 5);
        for n in 2..=(LIVE_NOTES as u64 + 2) {
            s.note_on(0, 5);
            s.end(voice_id(n));
        }
        s.note_on(0, 5);
        let c = per_note_bend(&mut s, 0, 5, 0xC000_0000);
        let told = controlled_voices(&c);
        assert!(told.contains(&voice_id(1)), "{told:?}");
    }

    /// `reset` is a fresh start, and what a Note Number was told goes with the
    /// rest (it clears the per-note state in place); `forget_notes` keeps it,
    /// as it keeps the bends.
    #[test]
    fn reset_forgets_the_per_note_values_and_forgetting_the_notes_keeps_them() {
        let mut s = Sim::new(POLY);
        per_note_controller(
            &mut s,
            0,
            5,
            RegisteredPerNoteController::Pitch7_25,
            PITCH_60,
        );
        s.core.forget_notes();
        let c = s.note_on(0, 5);
        assert!(
            matches!(c.last(), Some(VoiceCommand::Control { .. })),
            "{c:?}"
        );
        s.core.reset();
        s.voices.clear();
        let c = s.note_on(0, 5);
        assert!(
            !c.iter().any(|c| matches!(c, VoiceCommand::Control { .. })),
            "{c:?}"
        );
    }

    /// M2-104 section 7.4.5, Detach: all currently playing notes and previous
    /// notes on the referenced Note Number no longer respond to Per-Note
    /// Controllers, and later changes apply to future notes only.
    /// Detach, then Pitch, then Note On on the same number: the Pitch reaches
    /// the new voice (2) and never the detached one (1).
    /// Spec: m2-104/7.4.5#5
    #[test]
    fn after_a_detach_the_next_pitch_is_for_the_next_note_alone() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 5);
        assert_eq!(management(&mut s, 0, 5, PerNoteManagement::Detach), vec![]);
        // No voice responds: the value is only stored.
        per_note_controller(
            &mut s,
            0,
            5,
            RegisteredPerNoteController::Pitch7_25,
            PITCH_60,
        );
        let c = s.note_on(0, 5);
        let pitch = NoteControl::Pitch(Pitch::from_q7_25(PITCH_60));
        assert_eq!(
            c.last(),
            Some(&VoiceCommand::Control {
                id: voice_id(2),
                control: pitch
            })
        );
        // Later changes reach voice 2 and not voice 1.
        let c = per_note_bend(&mut s, 0, 5, 0xC000_0000);
        assert!(
            matches!(c[..], [VoiceCommand::Control { id: v, .. }] if v == voice_id(2)),
            "{c:?}"
        );
    }

    /// M2-104 section 7.4.5: with D=1 and S=1 the device first processes the
    /// Detach function, then performs the Reset function: the playing note
    /// keeps its values (it is told nothing), and the defaults apply to the
    /// next note, which starts with no per-note controller.
    /// Spec: m2-104/7.4.5#2, m2-104/7.4.5#4
    #[test]
    fn detach_and_reset_together_freeze_the_note_and_default_the_next() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 5);
        per_note_bend(&mut s, 0, 5, 0xC000_0000);
        assert_eq!(
            management(&mut s, 0, 5, PerNoteManagement::DetachAndReset),
            vec![]
        );
        let c = s.note_on(0, 5);
        assert!(
            c.iter().any(|c| matches!(c, VoiceCommand::Start { .. }))
                && !c.iter().any(|c| matches!(c, VoiceCommand::Control { .. })),
            "no controller follows the start: {c:?}"
        );
    }

    /// M2-104 section 7.4.5, Reset: all Per-Note Controllers on the referenced
    /// Note Number are reset to their default values. Without Detach the
    /// playing note is reset too, and the next note starts at the defaults.
    /// Spec: m2-104/7.4.5#3, m2-104/7.4.5#5
    #[test]
    fn a_reset_returns_the_playing_note_and_the_next_one_to_defaults() {
        let mut s = Sim::new(POLY);
        per_note_controller(&mut s, 0, 5, RegisteredPerNoteController::Volume, 1 << 30);
        s.note_on(0, 5);
        assert_eq!(
            management(&mut s, 0, 5, PerNoteManagement::Reset),
            vec![VoiceCommand::ResetControls(voice_id(1))]
        );
        let c = s.note_on(0, 5);
        assert!(
            !c.iter().any(|c| matches!(c, VoiceCommand::Control { .. })),
            "{c:?}"
        );
    }

    /// M2-104 Appendix B.2: Reset All Controllers does not reset per-note
    /// controllers.
    #[test]
    fn reset_all_controllers_leaves_per_note_controllers() {
        let mut s = Sim::new(POLY);
        per_note_controller(
            &mut s,
            0,
            5,
            RegisteredPerNoteController::Pitch7_25,
            PITCH_60,
        );
        s.control_change(0, 121, 0);
        let c = s.note_on(0, 5);
        assert!(
            matches!(c.last(), Some(VoiceCommand::Control { .. })),
            "{c:?}"
        );
    }

    // ---- channel controllers, glide and legato -----------------------------

    fn glide_of(c: &[VoiceCommand]) -> Option<Glide> {
        c.iter().find_map(|x| match x {
            VoiceCommand::Start { glide, .. } | VoiceCommand::Retarget { glide, .. } => *glide,
            _ => None,
        })
    }

    /// M2-104 section 7.4.8: a relative change of RPN 0/7, which the channel
    /// state does not keep, reaches the per-note state and moves the voice.
    #[test]
    fn a_relative_per_note_sensitivity_moves_the_bent_voice() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        s.send(
            0,
            ChannelVoice::PerNotePitchBend {
                note: NoteNumber::new(60).unwrap(),
                value: BendValue::new(0xC000_0000),
            },
            &One,
        );
        let relative = ChannelVoice::RelativeRegisteredController {
            controller: Rpn::SENSITIVITY_OF_PER_NOTE_PITCH_BEND,
            data: -(24 << 25),
        };
        assert!(!s.send(0, relative, &One).is_empty());
    }

    fn registered(index: u8, value: u32) -> ChannelVoice {
        ChannelVoice::RegisteredController {
            controller: Rpn::new(U7::MIN, U7::new(index).unwrap()),
            value: ControlValue::new(value),
        }
    }

    /// M1 p.14, Legato Footswitch: 40-7F turns monophonic legato
    /// response on, so a new Note-On before the Note-Off of the sounding note
    /// changes pitch without re-attacking, and turning it off returns the voice
    /// assignment mode (polyphonic or monophonic) to what it was; it is per
    /// channel.
    #[test]
    fn the_legato_footswitch_makes_a_channel_legato_until_it_is_up() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 68, 0x40);
        s.note_on(0, 60);
        let c = s.note_on(0, 62);
        assert!(
            matches!(c[..], [VoiceCommand::Retarget { id: v, .. }] if v == voice_id(1)),
            "{c:?}"
        );
        // Another channel is still polyphonic.
        s.note_on(1, 60);
        assert!(matches!(s.note_on(1, 62)[..], [VoiceCommand::Start { .. }]));
        // Up: poly again, and the first note's key sounds as the voice's.
        s.control_change(0, 68, 0x3F);
        assert!(matches!(s.note_on(0, 64)[..], [VoiceCommand::Start { .. }]));
    }

    /// M1 p.16, Example 2: `B0 54 3C` (PTC from #60), `90 40 40` (Note-On #64)
    /// is #64 with glide from #60, and a single Portamento Control message
    /// affects only the next Note-On on its channel. The glide is at the
    /// portamento time's rate, whatever portamento on/off says.
    #[test]
    fn a_portamento_control_glides_the_next_note_only() {
        let mut s = Sim::new(POLY);
        assert_eq!(s.control_change(0, 84, 60), []);
        let c = s.note_on(0, 64);
        let glide = glide_of(&c).expect("the note glides");
        assert_eq!(glide.from, NoteNumber::new(60).unwrap());
        // 400 cents at CC 5 = 0, the fastest rate of GM2 section 3.3.3's
        // figure (1,000 cent/msec): 0.4 ms.
        assert_eq!(glide.time, Seconds::new(0.0004), "{glide:?}");
        assert_eq!(glide_of(&s.note_on(0, 65)), None);
        // Another channel's note is not the one it is for.
        s.control_change(0, 84, 60);
        assert_eq!(glide_of(&s.note_on(1, 64)), None);
    }

    /// M1 p.16, Example 1: #60 on; `B0 54 3C` changes nothing in the
    /// current note; `90 40 40` re-tunes from #60 to #64 and assigns no new
    /// voice; `80 3C 40` changes nothing; `80 40 40` turns #64 off. The note is
    /// turned off by a note matching the Note-On key number, not the key number
    /// in the Portamento Control message.
    #[test]
    fn a_portamento_control_from_a_sounding_key_retunes_that_voice() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        assert_eq!(s.control_change(0, 84, 60), []);
        let c = s.note_on(0, 64);
        assert!(
            matches!(&c[..], [VoiceCommand::Retarget { id: v, key, glide: Some(g), .. }]
                if *v == voice_id(1) && *key == NoteNumber::new(64).unwrap() && g.from == NoteNumber::new(60).unwrap()),
            "{c:?}"
        );
        assert_eq!(s.note_off(0, 60), []);
        assert_eq!(s.note_off(0, 64), [release(1)]);
    }

    /// M1 p.16: in Mono mode, or with the Legato Footswitch on, a new overlapped
    /// note makes an immediate pitch jump to the key the Portamento Control
    /// message names, then a glide: the move
    /// leaves the Portamento Control's key, not the sounding one.
    #[test]
    fn a_legato_move_with_a_portamento_control_leaves_that_key() {
        let mut s = Sim::new(LEGATO);
        s.note_on(0, 60);
        s.control_change(0, 84, 55);
        let c = s.note_on(0, 64);
        assert!(
            matches!(&c[..], [VoiceCommand::Retarget { glide: Some(g), .. }] if g.from == NoteNumber::new(55).unwrap()),
            "{c:?}"
        );
    }

    /// GM2 section 3.3.8: Portamento On/Off defaults to 0 (OFF), values
    /// 0 to 63 are OFF and 64 to 127 are ON. With it on a note glides from the key struck before it,
    /// in the time GM2 section 3.3.3's rate gives the interval: at CC 5 = 127
    /// (0.01 cent/msec, the figure's slowest) a semitone takes 10 s; and the
    /// default (0) is the fastest, 1,000 cent/msec.
    #[test]
    fn portamento_on_glides_from_the_previous_key_at_the_time_cc_5_sets() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        assert_eq!(glide_of(&s.note_on(0, 61)), None, "off by default");
        s.control_change(0, 65, 63);
        assert_eq!(glide_of(&s.note_on(0, 62)), None, "63 is still off");
        s.control_change(0, 65, 64);
        s.control_change(0, 5, 127);
        let g = glide_of(&s.note_on(0, 63)).expect("on");
        assert_eq!(g.from, NoteNumber::new(62).unwrap());
        assert!((g.time.get() - 10.0).abs() < 1e-3, "{g:?}");
        s.control_change(0, 5, 0);
        let g = glide_of(&s.note_on(0, 75)).expect("on");
        assert_eq!(g.from, NoteNumber::new(63).unwrap());
        assert_eq!(g.time, Seconds::new(0.0012), "{g:?}");
    }

    /// RP-022: RPN 01 is Channel Fine Tuning and RPN 02 Channel Coarse Tuning;
    /// the channel's notes sound that far from their keys (M1 RPN table: fine is
    /// 14 bits centred at 2000H over 100 cents, coarse an MSB of semitones centred
    /// at 64), and a bend adds to it.
    #[test]
    fn channel_tuning_retunes_the_channel() {
        let mut s = Sim::new(POLY);
        // Coarse: MSB 65 is one semitone up.
        assert_eq!(
            retunes(&s.send(2, registered(2, 65 << 25), &One)),
            [(2, 1.0)]
        );
        // Fine: 0x3000 is half way between 0x2000 and 0x4000, 50 cents up.
        let r = retunes(&s.send(2, registered(1, 0x3000 << 18), &One));
        assert_eq!(r[0].1, 1.5, "{r:?}");
        // Full bend up at range 2 adds 2.
        let r = retunes(&s.send(2, bend(u32::MAX), &One));
        assert_eq!(r[0].1, 3.5, "{r:?}");
        // Another channel is untouched.
        assert!(s.core.channel_pitch(MidiChannel::new(3).unwrap()).get() == 0.0);
    }

    /// Channel Coarse Tuning (RPN 2) carries its semitones in the top 7 bits of
    /// the data and ignores the 25 below (M2-104 section 7.4.7.1), and so does
    /// Portamento Control (CC 84, section 7.4.6.1), whose source key is the
    /// top 7 bits of the Control Change value.
    /// Spec: m2-104/7.4.7.1#2, m2-104/7.4.6.1#1
    #[test]
    fn coarse_tuning_and_portamento_control_ignore_the_low_25_bits() {
        for below in [0, 1, 0x01FF_FFFF] {
            let mut s = Sim::new(POLY);
            assert_eq!(
                retunes(&s.send(2, registered(2, 65 << 25 | below), &One)),
                [(2, 1.0)],
                "{below:#x}"
            );
            let mut s = Sim::new(POLY);
            s.send(
                0,
                ChannelVoice::ControlChange {
                    controller: ControllerNumber::PORTAMENTO_CONTROL,
                    value: ControlValue::new(60 << 25 | below),
                },
                &One,
            );
            let glide = glide_of(&s.note_on(0, 64)).expect("the note glides");
            assert_eq!(glide.from, NoteNumber::new(60).unwrap(), "{below:#x}");
        }
    }

    /// RP-015: Expression (#11) goes to 127, Modulation (#1) to 0, the pedals
    /// (#64, #65, #66, #67) to 0 and channel pressure to 0; Volume (#7), Pan
    /// (#10) and the registered and non-registered parameters (the Modulation
    /// Depth Range, the tuning and the sensitivity) are not reset; and it is
    /// the channel's own.
    #[test]
    fn reset_all_controllers_follows_rp_015_on_its_channel() {
        let mut s = Sim::new(POLY);
        for c in [0, 1] {
            s.control_change(c, 1, 100);
            s.control_change(c, 7, 50);
            s.control_change(c, 10, 20);
            s.control_change(c, 11, 30);
            s.control_change(c, 65, 127);
            s.send(c, ChannelVoice::ChannelPressure(ControlValue::MAX), &One);
            s.send(c, registered(5, 1 << 25), &One);
            s.send(c, registered(2, 66 << 25), &One);
        }
        s.control_change(0, 121, 0);
        let ch = s.core.channel(MidiChannel::new(0).unwrap());
        // A default or reset value is the 14-bit MIDI 1.0 MSB with a zero
        // LSB; a value the test sends is the 32-bit word of its Control Change.
        let reset_to = |cc: u8| Normalized::clamped(f64::from(cc) * 128.0 / 16383.0);
        let sent =
            |cc: u8| Normalized::clamped(f64::from(u32::from(cc) << 25) / f64::from(u32::MAX));
        assert_eq!(ch.expression(), reset_to(127));
        assert_eq!(ch.modulation(), Normalized::MIN);
        assert_eq!(ch.pressure(), Normalized::MIN);
        assert!(!ch.is_portamento_on());
        assert_eq!(ch.volume(), sent(50));
        assert_eq!(ch.pan_steps(), {
            let mut probe = Sim::new(POLY);
            probe.control_change(0, 10, 20);
            probe.core.channel(MidiChannel::new(0).unwrap()).pan_steps()
        });
        assert_eq!(ch.modulation_range(), tutti_units::Cents::new(100.0));
        assert_eq!(
            s.core.channel_pitch(MidiChannel::new(0).unwrap()).get(),
            2.0
        );
        // Channel 1 heard none of it.
        let other = s.core.channel(MidiChannel::new(1).unwrap());
        assert_eq!(other.modulation(), sent(100));
        assert_eq!(other.expression(), sent(30));
        assert_eq!(other.pressure(), Normalized::MAX);
        assert!(other.is_portamento_on());
    }

    /// RP-015: **Reset All Controllers returns every state of
    /// `RESET_ALL_CONTROLLERS` to a fresh channel's**: each one is disturbed
    /// by the message that sets it, and after CC 121 the channel equals a
    /// fresh one (Volume and Pan, which the list leaves out, stay as they were)
    /// and the pedals the list names are up, so a note released under the
    /// sustain pedal ends at once.
    #[test]
    fn reset_all_controllers_returns_every_listed_state_and_keeps_the_rest() {
        let mut s = Sim::new(POLY);
        let fresh = *s.core.channel(MidiChannel::new(0).unwrap());
        s.control_change(0, 7, 90);
        s.control_change(0, 10, 30);
        let volume_and_pan = |s: &Sim| {
            let c = s.core.channel(MidiChannel::new(0).unwrap());
            (c.volume(), c.pan_steps())
        };
        assert_ne!(volume_and_pan(&s), (fresh.volume(), fresh.pan_steps()));
        for state in ResetState::RESET_ALL_CONTROLLERS {
            let disturbed = match state {
                ResetState::Controller(c) if c == ControllerNumber::EXPRESSION => {
                    ChannelVoice::control_change(c, ControlValue::new(0x4000_0000))
                }
                ResetState::Controller(c) => {
                    ChannelVoice::control_change(c, ControlValue::new(0xC000_0000))
                }
                ResetState::ChannelPressure => ChannelVoice::ChannelPressure(ControlValue::MAX),
                ResetState::PitchBend => bend(u32::MAX),
                other => panic!("{other:?} is not in the list"),
            };
            s.send(0, disturbed, &One);
        }
        s.note_on(0, 60);
        assert_eq!(s.note_off(0, 60), [], "the pedal holds it");
        assert_ne!(*s.core.channel(MidiChannel::new(0).unwrap()), fresh);
        let reset = s.control_change(0, 121, 0);
        assert!(reset.contains(&release(1)), "the pedal went up: {reset:?}");
        // The same notes and Volume and Pan, nothing disturbed.
        let mut untouched = Sim::new(POLY);
        untouched.control_change(0, 7, 90);
        untouched.control_change(0, 10, 30);
        untouched.note_on(0, 60);
        untouched.note_off(0, 60);
        assert_eq!(
            s.core.channel(MidiChannel::new(0).unwrap()),
            untouched.core.channel(MidiChannel::new(0).unwrap())
        );
    }

    /// RP-015: polyphonic pressure for all notes resets to 0. The Registered
    /// and Assignable Per-Note Controllers and Per-Note Pitch Bend are the ones
    /// M2-104 Appendix B.2 says are not reset.
    #[test]
    fn reset_all_controllers_zeroes_poly_pressure_and_leaves_the_other_per_note_values() {
        let mut s = Sim::new(POLY);
        s.send(
            0,
            ChannelVoice::PolyPressure {
                note: NoteNumber::new(60).unwrap(),
                value: ControlValue::new(1 << 31),
            },
            &One,
        );
        per_note_controller(&mut s, 0, 60, RegisteredPerNoteController::Volume, 1 << 30);
        s.note_on(0, 60);
        let c = s.control_change(0, 121, 0);
        assert!(
            c.iter().any(|x| matches!(
                x,
                VoiceCommand::Control {
                    control: NoteControl::Pressure(ControlValue::MIN),
                    ..
                }
            )),
            "{c:?}"
        );
        assert!(
            !c.iter().any(|x| matches!(
                x,
                VoiceCommand::Control {
                    control: NoteControl::Registered(..),
                    ..
                }
            )),
            "{c:?}"
        );
    }

    /// CA-026: RPN 5 scales Control Change 1; GM2 section 3.3.2 has the depth of
    /// change at the maximum value be the Modulation Depth Range, section 3.4.4:
    /// default +/-50 cents, and MSB 01H with LSB 00H is one semitone.
    #[test]
    fn the_modulation_depth_range_scales_the_wheel() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 1, 127);
        s.control_change(0, 33, 127);
        let depth = |s: &Sim| {
            let c = s.core.channel(MidiChannel::new(0).unwrap());
            modulation_depth(c.modulation(), c.modulation_range()).get()
        };
        assert_eq!(depth(&s), 50.0);
        s.send(0, registered(5, 1 << 25), &One);
        assert_eq!(depth(&s), 100.0);
    }

    /// M2-104 section 7.4.6: a MIDI 2.0 Control Change has a 32-bit value,
    /// and the channel's state keeps all of it, so full scale reads 1.
    #[test]
    fn a_midi2_controller_reaches_the_channel_state_at_full_resolution() {
        let mut s = Sim::new(POLY);
        for controller in [
            ControllerNumber::MODULATION_WHEEL,
            ControllerNumber::CHANNEL_VOLUME,
            ControllerNumber::EXPRESSION,
        ] {
            s.send(
                0,
                ChannelVoice::control_change(controller, ControlValue::MAX),
                &One,
            );
        }
        let ch = s.core.channel(MidiChannel::new(0).unwrap());
        assert_eq!(
            (ch.modulation(), ch.volume(), ch.expression()),
            (Normalized::MAX, Normalized::MAX, Normalized::MAX)
        );
    }

    /// M1 Channel Pressure is per channel: the value is the channel's own.
    #[test]
    fn channel_pressure_is_per_channel() {
        let mut s = Sim::new(POLY);
        s.send(
            3,
            ChannelVoice::ChannelPressure(ControlValue::new(1 << 31)),
            &One,
        );
        assert_eq!(
            s.core
                .channel(MidiChannel::new(3).unwrap())
                .pressure()
                .get(),
            f64::from(1_u32 << 31) / f64::from(u32::MAX)
        );
        assert_eq!(
            s.core.channel(MidiChannel::new(0).unwrap()).pressure(),
            Normalized::MIN
        );
    }

    // ---- random streams ------------------------------------------------

    /// A draw in `0..n` from the stream.
    fn random_below(rng: &mut SplitMix64, n: u64) -> u64 {
        rng.next_u64() % n
    }

    /// Random streams of notes (one and two layers), pedals, panics and
    /// resets, in every mode and strategy, against what must hold after every
    /// message:
    /// - never more voices than the polyphony;
    /// - `Steal::Never` disturbs no sounding voice when it drops a note;
    /// - a mono or legato channel has at most one unreleased voice for each
    ///   layer, all on the key at the top of its key stack when it has one;
    /// - after every key and pedal is let go, no note is unreleased;
    /// - every command names a voice the instrument has.
    #[test]
    fn random_streams_keep_their_invariants() {
        for stream in 0..400u64 {
            let mut rng = SplitMix64::new(
                0x9E37_79B9_7F4A_7C15 ^ (stream + 1).wrapping_mul(0xD1B5_4A32_D192_ED03),
            );
            let mode = [Mode::Poly, Mode::Mono, Mode::Legato][(stream % 3) as usize];
            let steal = [
                Steal::By(Order::Oldest),
                Steal::By(Order::Newest),
                Steal::By(Order::Quietest),
                Steal::By(Order::HighestNote),
                Steal::By(Order::LowestNote),
                Steal::Never,
            ][((stream / 3) % 6) as usize];
            let rules = POLY
                .with_mode(mode)
                .with_steal(steal)
                .with_polyphony(NonZeroUsize::new(6).unwrap())
                .with_retrigger(if stream % 2 == 0 {
                    Retrigger::Replace
                } else {
                    Retrigger::Layer
                });
            let layers = stream % 4 >= 2;
            let mut s = Sim::new(rules);
            // What the keys are, in the order they went down.
            let mut order: [Vec<u8>; 2] = [vec![], vec![]];
            let mut pedal = [false; 2];
            let mut sostenuto_down = [false; 2];
            // Each channel's Mono or Poly flag, which the Mode messages move.
            let mut mono = [mode != Mode::Poly; 2];
            // Voices a pedal kept from when the channel was Poly: a Mono
            // channel takes over one a layer and leaves the others to the pedal.
            let mut from_poly: [Vec<VoiceId>; 2] = [vec![], vec![]];
            let pair = Pair { group: 0, scope: 0 };
            for _ in 0..80 {
                let c = random_below(&mut rng, 2) as u8;
                let channel_index = usize::from(c);
                // More distinct keys than the key stack holds.
                let k = 40 + random_below(&mut rng, 24) as u8;
                let before: Vec<VoiceId> = s.voices.iter().map(|v| v.id).collect();
                let full = s.voices.len() >= 6;
                let choice = random_below(&mut rng, 16);
                let is_note_message = choice <= 8;
                let commands = match choice {
                    0..=4 => {
                        order[channel_index].retain(|&x| x != k);
                        order[channel_index].push(k);
                        if layers {
                            s.note_on_with(c, k, &pair)
                        } else {
                            s.note_on(c, k)
                        }
                    }
                    5..=8 => {
                        order[channel_index].retain(|&x| x != k);
                        if layers {
                            s.note_off_with(c, k, &pair)
                        } else {
                            s.note_off(c, k)
                        }
                    }
                    9 => {
                        pedal[channel_index] = !pedal[channel_index];
                        s.control_change(c, 64, if pedal[channel_index] { 127 } else { 0 })
                    }
                    10 => {
                        order[channel_index].clear();
                        let number =
                            [120, 123, 124, 125, 126, 127][random_below(&mut rng, 6) as usize];
                        match number {
                            126 => {
                                if !mono[channel_index] {
                                    from_poly[channel_index] = s
                                        .core
                                        .notes
                                        .iter()
                                        .filter(|n| n.channel.get() == c)
                                        .map(|n| n.id)
                                        .collect();
                                }
                                mono[channel_index] = true;
                            }
                            127 => mono[channel_index] = false,
                            _ => {}
                        }
                        s.control_change(c, number, u8::from(number == 126))
                    }
                    11 => {
                        pedal[channel_index] = false;
                        sostenuto_down[channel_index] = false;
                        s.control_change(c, 121, 0)
                    }
                    12 => {
                        sostenuto_down[channel_index] = !sostenuto_down[channel_index];
                        s.control_change(
                            c,
                            66,
                            if sostenuto_down[channel_index] {
                                127
                            } else {
                                0
                            },
                        )
                    }
                    _ => {
                        // The instrument ends a voice by itself (a sample ran
                        // out): the core is told at the next note message.
                        if !s.voices.is_empty() {
                            let at = random_below(&mut rng, s.voices.len() as u64) as usize;
                            let gone = s.voices[at].id;
                            s.end(gone);
                        }
                        vec![]
                    }
                };
                assert!(
                    s.voices.len() <= 6,
                    "stream {stream}: {} voices",
                    s.voices.len()
                );
                if is_note_message {
                    // Every command names a voice the instrument has, or one
                    // this very message starts.
                    for command in &commands {
                        let named = match *command {
                            VoiceCommand::Release { id, .. }
                            | VoiceCommand::Cut(id)
                            | VoiceCommand::Damp(id)
                            | VoiceCommand::Recapture(id)
                            | VoiceCommand::Retarget { id, .. }
                            | VoiceCommand::Tune { id, .. }
                            | VoiceCommand::Control { id, .. }
                            | VoiceCommand::ResetControls(id) => Some(id),
                            VoiceCommand::Start { steal, .. } => steal,
                            VoiceCommand::Retune { .. } => None,
                        };
                        if let Some(v) = named {
                            assert!(
                                before.contains(&v) || starts_in(&commands, v),
                                "stream {stream}: {command:?} names a voice the instrument lacks"
                            );
                        }
                    }
                    // And the core keeps no voice the instrument lacks.
                    assert!(
                        s.core
                            .notes
                            .iter()
                            .all(|n| s.voices.iter().any(|v| v.id == n.id)),
                        "stream {stream}: the core holds a voice the instrument ended"
                    );
                }
                if steal == Steal::Never && full && !mono[channel_index] && choice <= 4 {
                    assert!(
                        before.iter().all(|b| s.voices.iter().any(|v| v.id == *b)),
                        "stream {stream}: Never disturbed a voice: {commands:?}"
                    );
                }
                {
                    for channel_number in
                        (0..2u8).filter(|&channel_number| mono[usize::from(channel_number)])
                    {
                        // The stack is the keys that are down, the
                        // newest DOWN_KEYS of them, in order.
                        let stack = &s.core.keys_down[usize::from(channel_number)];
                        let keys: Vec<u8> =
                            stack.keys[..stack.len].iter().map(|k| k.0.get()).collect();
                        let o = &order[usize::from(channel_number)];
                        assert_eq!(
                            keys,
                            o[o.len().saturating_sub(DOWN_KEYS)..],
                            "stream {stream}: channel {channel_number}'s stack"
                        );
                        let unreleased: Vec<&Note> = s
                            .core
                            .notes
                            .iter()
                            .filter(|n| n.channel.get() == channel_number && !n.released)
                            .filter(|n| !from_poly[usize::from(channel_number)].contains(&n.id))
                            .collect();
                        let layers_n = if layers { 2 } else { 1 };
                        for tag in 0..layers_n {
                            assert!(
                                unreleased.iter().filter(|n| n.tag == tag).count() <= 1,
                                "stream {stream}: two unreleased voices of layer {tag} on channel {channel_number}"
                            );
                        }
                        if let Some((top, _)) = stack.top() {
                            assert!(
                                unreleased.iter().all(|n| n.key == top),
                                "stream {stream}: channel {channel_number} sounds {:?}, the stack's top is {top:?}",
                                unreleased.iter().map(|n| n.key).collect::<Vec<_>>()
                            );
                        }
                    }
                }
            }
            // Let everything go.
            for c in 0..2u8 {
                if pedal[usize::from(c)] {
                    s.control_change(c, 64, 0);
                }
                if sostenuto_down[usize::from(c)] {
                    s.control_change(c, 66, 0);
                }
                // A mono channel that returned to a key that is down needs the keys
                // let go again to reach the last.
                for _ in 0..2 {
                    for k in 40..64u8 {
                        if layers {
                            s.note_off_with(c, k, &pair);
                        } else {
                            s.note_off(c, k);
                        }
                    }
                }
            }
            assert!(
                s.core.notes.iter().all(|n| n.released),
                "stream {stream}: a note is still unreleased after every key and pedal went: {:?}",
                s.core.notes.iter().filter(|n| !n.released).count()
            );
        }
    }

    /// Random streams of pitch bends, RPN 0 and resets against a model that
    /// keeps the wheel and the sensitivity of each channel: every `Retune`
    /// says the model's figure, and a bend always retunes its own channel.
    #[test]
    fn random_bend_streams_match_the_model() {
        for stream in 0..200u64 {
            let mut rng = SplitMix64::new(
                0xA5A5_1234_5678_9ABC ^ (stream + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15),
            );
            let mut s = Sim::new(POLY);
            let mut pos = [0.0f64; 16];
            let mut range = [2.0f64; 16];
            for _ in 0..40 {
                let c = random_below(&mut rng, 16) as u8;
                let channel_index = usize::from(c);
                let (commands, bent) = match random_below(&mut rng, 4) {
                    0 | 1 => {
                        let raw = (random_below(&mut rng, 1 << 32)) as u32;
                        pos[channel_index] = (f64::from(raw) - 2147483648.0) / 2147483648.0;
                        (s.send(c, bend(raw), &One), true)
                    }
                    2 => {
                        let r = random_below(&mut rng, 24) as f32;
                        range[channel_index] = f64::from(r);
                        (s.send(c, rpn0(r), &One), true)
                    }
                    _ => {
                        pos[channel_index] = 0.0;
                        (s.control_change(c, 121, 0), true)
                    }
                };
                for (ch, got) in retunes(&commands) {
                    let chu = usize::from(ch);
                    let want = pos[chu] * range[chu];
                    assert!(
                        (got - want).abs() < 1e-3,
                        "stream {stream}: channel {ch} retuned to {got}, the model says {want}"
                    );
                }
                if bent {
                    assert!(
                        retunes(&commands).iter().any(|r| r.0 == c),
                        "stream {stream}: a message on channel {c} did not retune it"
                    );
                }
            }
        }
    }

    fn starts_in(commands: &[VoiceCommand], v: VoiceId) -> bool {
        commands
            .iter()
            .any(|c| matches!(c, VoiceCommand::Start { id, .. } if *id == v))
    }
    // ---- the chase ------------------------------------------------------

    /// A channel's state, whatever a performer set, as a successor reads it
    /// from the chase: feeding `chase`'s messages to a fresh core leaves every
    /// channel's [`ControllerState`] equal to the original's (the spec of a
    /// chase: it sets what was set).
    #[test]
    fn a_fresh_core_fed_the_chase_holds_the_same_channel_state() {
        let mut a = Sim::new(POLY);
        for (c, n, v) in [
            (0, 7, 33),
            (0, 39, 5),
            (0, 10, 100),
            (0, 11, 60),
            (0, 1, 90),
            (0, 33, 17),
            (0, 5, 40),
            (0, 65, 127),
            (0, 68, 127),
            (0, 64, 127),
            (0, 84, 61),
            (3, 7, 12),
            (15, 42, 99),
        ] {
            a.control_change(c, n, v);
        }
        let registered = |index: u8, value: u32| ChannelVoice::RegisteredController {
            controller: Rpn::new(U7::MIN, U7::new(index).unwrap()),
            value: ControlValue::new(value),
        };
        a.send(2, registered(0, (7 << 25) | (25 << 18)), &One);
        a.send(2, registered(1, 0x1234 << 18), &One);
        a.send(2, registered(2, 70 << 25), &One);
        a.send(2, registered(5, (3 << 25) | (64 << 18)), &One);
        a.send(
            2,
            ChannelVoice::PitchBend(BendValue::new(0xC000_0000)),
            &One,
        );
        a.send(
            2,
            ChannelVoice::ChannelPressure(ControlValue::new(0x4000_0000)),
            &One,
        );

        let mut messages = Vec::new();
        a.core.chase(Group::new(2).unwrap(), |u| messages.push(u));
        assert!(messages.len() <= VoiceAllocator::CHASE_MESSAGES);
        // A 7-bit value goes out widened to the corners of 32 bits (M2-115):
        // the portamento switch at 127 is the full-scale word.
        let switch = messages.iter().find_map(|ump| match ump.decode() {
            Ok(Message::Midi2ChannelVoice(
                _,
                ChannelVoice::ControlChange { controller, value },
            )) if controller == ControllerNumber::PORTAMENTO_ON_OFF => Some(value),
            _ => None,
        });
        assert_eq!(switch, Some(ControlValue::MAX));

        let mut b = Sim::new(POLY);
        for ump in messages {
            let Ok(Message::Midi2ChannelVoice(address, voice)) = ump.decode() else {
                panic!("a chase message is MIDI 2.0 channel voice: {ump:?}");
            };
            assert_eq!(address.group, Group::new(2).unwrap());
            b.core.step(address.channel, voice, &One, |_| None);
        }
        assert_eq!(b.core.channels(), a.core.channels());
        // The pedal too: lifting it releases a note that only it holds.
        let struck = b.note_on(0, 60);
        assert!(starts_in(&struck, voice_id(1)));
        b.note_off(0, 60);
        let up = b.control_change(0, 64, 0);
        assert!(
            up.contains(&release(1)),
            "the chased pedal kept the note: {up:?}"
        );
    }

    /// A core nobody touched has nothing to chase.
    #[test]
    fn a_fresh_core_chases_nothing() {
        let mut n = 0;
        VoiceAllocator::new(POLY).chase(Group::MIN, |_| n += 1);
        assert_eq!(n, 0);
    }

    /// M1 p.16: "In all modes, the note is turned off by a note that matches the
    /// Note-On key number". A voice the damper keeps, moved by a Portamento
    /// Control, is the new key's: the damper coming up leaves it, and the new
    /// key's Note Off releases it.
    #[test]
    fn a_portamento_control_gives_a_pedal_kept_voice_to_the_new_key() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        s.control_change(0, 64, 127);
        assert_eq!(s.note_off(0, 60), []);
        s.control_change(0, 84, 60);
        let c = s.note_on(0, 64);
        assert!(matches!(c[..], [VoiceCommand::Retarget { .. }]), "{c:?}");
        assert_eq!(s.control_change(0, 64, 0), [], "key 64 is down");
        assert_eq!(s.core.phase(voice_id(1)), Some(Phase::Key));
        assert_eq!(s.note_off(0, 64), [release(1)]);
    }

    /// M1 p.16: "If there is a currently sounding voice whose note number is
    /// coincident with the source note number, the voice's pitch will glide to
    /// the new Note-On's pitch ... without re-attacking. Then, no new voice
    /// should be assigned." A voice in its release still sounds, and one in a
    /// Mono channel is no exception.
    #[test]
    fn a_portamento_control_moves_a_sounding_voice_in_every_mode() {
        for rules in [POLY, MONO, LEGATO] {
            for released in [true, false] {
                let mut s = Sim::new(rules);
                s.note_on(0, 60);
                if released {
                    assert_eq!(s.note_off(0, 60), [release(1)]);
                }
                s.control_change(0, 84, 60);
                let c = s.note_on(0, 64);
                assert!(
                    matches!(c[..], [VoiceCommand::Retarget { id, .. }] if id == voice_id(1)),
                    "{:?}, released {released}: {c:?}",
                    rules.mode
                );
                assert_eq!(s.core.phase(voice_id(1)), Some(Phase::Key));
                if !released {
                    // Example 1: `80 3C 40` changes nothing.
                    assert_eq!(s.note_off(0, 60), [], "{:?}", rules.mode);
                }
                assert_eq!(s.note_off(0, 64), [release(1)], "{:?}", rules.mode);
            }
        }
    }

    /// A Note Off is the per-note state's too: the tail it releases, pushed out
    /// by later strikes of its number, is no loss (M2-104 section 7.4.5: a
    /// previous note responds until then). All Notes Off is the same for the
    /// keys that are down (M1 p.24).
    #[test]
    fn a_released_strike_the_per_note_state_evicts_is_no_loss() {
        let rules = POLY.with_polyphony(NonZeroUsize::new(16).unwrap());
        let mut by_note_off = Sim::new(rules);
        let mut by_all_notes_off = Sim::new(rules);
        for _ in 0..=LIVE_NOTES {
            by_note_off.note_on(0, 60);
            by_note_off.note_off(0, 60);
            by_all_notes_off.note_on(0, 60);
            by_all_notes_off.control_change(0, 123, 0);
        }
        assert_eq!(by_note_off.core.losses(), Losses::ZERO);
        assert_eq!(by_all_notes_off.core.losses(), Losses::ZERO);
    }

    /// M1 p.A-4: a transmitter sends a Note Off for every Note On, and a receiver
    /// may sound two Note Ons of a key on two voices. So each Note Off ends one
    /// of the layered strikes, all of its voices, the oldest first, as
    /// `PerNoteState` matches them.
    #[test]
    fn each_note_off_ends_the_oldest_layered_strike() {
        let pair = Pair { group: 0, scope: 0 };
        let mut s = Sim::new(POLY.with_retrigger(Retrigger::Layer));
        s.note_on_with(0, 60, &pair);
        s.note_on_with(0, 60, &pair);
        assert_eq!(s.note_off(0, 60), [release(1), release(2)]);
        assert_eq!(s.note_off(0, 60), [release(3), release(4)]);
        assert_eq!(s.note_off(0, 60), []);
        // A strike the damper keeps has had its Note Off: the next one is for
        // the strike whose key is down.
        let mut s = Sim::new(POLY.with_retrigger(Retrigger::Layer));
        s.control_change(0, 64, 127);
        s.note_on(0, 60);
        s.note_off(0, 60);
        s.note_on(0, 60);
        s.note_off(0, 60);
        assert_eq!(s.control_change(0, 64, 0), [release(1), release(2)]);
    }

    /// M1 p.22: in Mono mode a second Note On before the first Note Off "should
    /// change pitch to the new note, but not restart the envelopes". The
    /// re-attack is [`Mode::Mono`]'s, an instrument's choice; a channel that a
    /// Mono Mode On made monophonic plays legato.
    #[test]
    fn a_mono_mode_on_channel_moves_its_voice_on_an_overlap() {
        let mut s = Sim::new(POLY);
        s.control_change(0, 126, 1);
        s.note_on(0, 60);
        let c = s.note_on(0, 62);
        assert!(
            matches!(c[..], [VoiceCommand::Retarget { id, .. }] if id == voice_id(1)),
            "{c:?}"
        );
    }

    /// GM2 section 2.5: Mode 4 is for M=1 alone, and "any other value of M is
    /// invalid, causing the Mode message to be ignored": it turns no note off.
    ///
    /// Spec: gm2/rx/mode-4
    #[test]
    fn a_mono_mode_on_for_other_than_one_channel_is_ignored() {
        for m in [0, 2, 16] {
            let mut s = Sim::new(POLY);
            s.note_on(0, 60);
            assert_eq!(s.control_change(0, 126, m), [], "M = {m}");
            s.note_on(0, 62);
            assert_eq!(s.core.notes.len(), 2, "still Poly, M = {m}");
        }
    }

    /// RP-015 lists what Reset All Controllers resets: controllers, pedals,
    /// parameter numbers, pitch bend and pressures. The keys that are down are
    /// none of them, so a Mono or Legato channel still returns to one.
    ///
    /// Spec: rp-015/rx/keeps
    #[test]
    fn reset_all_controllers_keeps_the_keys_that_are_down() {
        for rules in [MONO, LEGATO] {
            let mut s = Sim::new(rules);
            s.note_on(0, 60);
            s.note_on(0, 64);
            s.control_change(0, 121, 0);
            let c = s.note_off(0, 64);
            assert!(
                matches!(c[..], [VoiceCommand::Start { key, .. } | VoiceCommand::Retarget { key, .. }]
                    if key == NoteNumber::new(60).unwrap()),
                "{:?}: {c:?}",
                rules.mode
            );
        }
    }

    /// Channels 10 and 11, the two GM2 section 2.4 has serve as Rhythm Channels,
    /// marked as Rhythm Channels of a polyphonic instrument.
    fn rhythm() -> VoiceConfig {
        POLY.with_rhythm_channels(drum_channels())
    }

    /// Channels 10 and 11.
    fn drum_channels() -> Set<MidiChannel> {
        [9, 10].into_iter().filter_map(MidiChannel::new).collect()
    }

    /// A drum set in which `0` is the one key a Note Off ends, as note 88 of
    /// GM2's Orchestra Set.
    struct DrumSet(u8);
    impl Patch for DrumSet {
        fn voices(
            &self,
            channel: MidiChannel,
            key: NoteNumber,
            velocity: Velocity,
            spec: &mut dyn FnMut(VoiceSpec),
        ) {
            One.voices(channel, key, velocity, spec);
        }

        fn rhythm_note_ends_at_note_off(&self, _: MidiChannel, key: NoteNumber) -> bool {
            key.get() == self.0
        }
    }

    /// GM2 section 2.8.1: "Note Off messages are ignored on Rhythm Channels",
    /// but for the keys the instrument's drum set names (note 88 of the
    /// Orchestra Set, 47 to 84 of the SFX Set). All Notes Off still turns them
    /// off (section 3.5.3).
    ///
    /// Spec: gm2/rx/rhythm-note-off
    #[test]
    fn a_rhythm_channel_ignores_note_off_but_for_the_keys_its_patch_names() {
        for c in [9, 10] {
            let mut s = Sim::new(rhythm());
            s.note_on_with(c, 38, &DrumSet(88));
            s.note_on_with(c, 88, &DrumSet(88));
            assert_eq!(s.note_off_with(c, 38, &DrumSet(88)), []);
            assert_eq!(s.note_off_with(c, 88, &DrumSet(88)), [release(2)]);
            assert_eq!(s.control_change(c, 123, 0), [release(1)]);
        }
        // Any other channel is a Melody Channel.
        let mut s = Sim::new(rhythm());
        s.note_on(0, 38);
        assert_eq!(s.note_off(0, 38), [release(1)]);
    }

    /// GM2 sections 3.3.7 and 3.3.9: "Rhythm Channels shall not respond to"
    /// the damper or to sostenuto, which is a recommendation the rules can
    /// turn down.
    #[test]
    fn a_rhythm_channel_ignores_the_damper_and_sostenuto() {
        let drums = DrumSet(60);
        for (rules, ignored) in [
            (rhythm(), true),
            (rhythm().with_recommended_ignores(false), false),
        ] {
            let mut s = Sim::new(rules);
            s.control_change(9, 64, 127);
            s.note_on_with(9, 60, &drums);
            let off = s.note_off_with(9, 60, &drums);
            assert_eq!(off == [release(1)], ignored, "damper: {off:?}");
            let mut s = Sim::new(rules);
            s.note_on_with(9, 60, &drums);
            s.control_change(9, 66, 127);
            let off = s.note_off_with(9, 60, &drums);
            assert_eq!(off == [release(1)], ignored, "sostenuto: {off:?}");
        }
    }

    /// GM2 sections 3.3.2, 3.3.8, 3.4 and 3.6 to 3.7: "Rhythm Channels shall
    /// not respond to" Modulation Depth, Portamento On/Off, Pitch Bend
    /// Sensitivity, Channel Fine and Coarse Tuning, Modulation Depth Range,
    /// Pitch Bend or Channel Pressure.
    #[test]
    fn a_rhythm_channel_takes_no_bend_pressure_modulation_or_tuning() {
        let mut s = Sim::new(rhythm());
        let channel = MidiChannel::new(9).unwrap();
        let fresh = *s.core.channel(channel);
        assert_eq!(s.send(9, bend(u32::MAX), &One), []);
        let pressure = ChannelVoice::ChannelPressure(ControlValue::MAX);
        assert_eq!(s.send(9, pressure, &One), []);
        for controller in [1, 33, 65] {
            s.control_change(9, controller, 127);
        }
        for rpn in [0, 1, 2, 5] {
            assert_eq!(s.send(9, registered(rpn, 90 << 25), &One), [], "RPN {rpn}");
        }
        assert_eq!(*s.core.channel(channel), fresh);
        s.note_on(9, 38);
        assert_eq!(glide_of(&s.note_on(9, 40)), None);

        // Turned down, the channel reads them; the device's master tuning still
        // does not move it.
        let mut s = Sim::new(rhythm().with_recommended_ignores(false));
        assert_eq!(s.send(9, bend(u32::MAX), &One).len(), 1);
        s.control_change(9, 1, 127);
        assert_eq!(
            s.core.channel(channel).modulation(),
            Normalized::clamped(f64::from(127_u32 << 25) / f64::from(u32::MAX))
        );
    }

    /// GM2 section 2.5 has Mode 4 on Melody Channels, and section 3.5.6 leaves a
    /// Rhythm Channel's mode to the receiver. Here it stays polyphonic: a mono
    /// channel returns to a key at a Note Off, which a Rhythm Channel ignores.
    #[test]
    fn a_rhythm_channel_stays_polyphonic() {
        for rules in [MONO, LEGATO, POLY] {
            let mut s = Sim::new(rules.with_rhythm_channels(drum_channels()));
            s.control_change(9, 126, 1);
            s.control_change(9, 68, 127);
            s.note_on(9, 36);
            s.note_on(9, 38);
            assert_eq!(s.core.notes.iter().filter(|n| !n.released).count(), 2);
        }
    }

    /// GM2 sections 3.5.4 and 3.5.5: Omni Mode Off and On turn the channel's
    /// notes off and do not change the mode, Omni not being supported. So All
    /// Notes Off is still obeyed after Omni Mode On, which M1 p.24 would have a
    /// receiver with Omni on ignore.
    ///
    /// Spec: gm2/rx/omni-messages
    #[test]
    fn omni_mode_on_leaves_all_notes_off_obeyed_and_the_channel_polyphonic() {
        let mut s = Sim::new(POLY);
        s.note_on(0, 60);
        assert_eq!(s.control_change(0, 125, 0), [release(1)]);
        s.note_on(0, 62);
        s.note_on(0, 64);
        assert_eq!(s.control_change(0, 123, 0), [release(2), release(3)]);
    }
}
