//! What an MPE output sends for MIDI 2.0 input: the [`Sender`] an output edge
//! runs, over the MPE Profile zones (M2-120) or the MPE 1.1 zones (M1-100).

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cmp::Reverse;

use tutti_midi_ci_profiles::mpe::{
    self as profile_mpe, ControllerSupport, ExpressionController, Features, PitchBendSupport,
    ZoneSet,
};
use tutti_midi_set::Set;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::control_change::{ChannelState, ControllerNumber, StateValue};
use tutti_midi1::parameter_number::{DataEntry, Rpn};
use tutti_midi1::{MidiChannel, U7};
use tutti_mpe::zone::{Configuration, Kind as Side, MemberCount};
use tutti_mpe::{Zones as Mpe11Zones, mcm};
use tutti_ump::function_block::GroupsSpanned;
use tutti_ump::midi2::{
    Attribute, BendValue, ChannelVoice, ControlValue, Pitch, RegisteredPerNoteController, Velocity,
};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::translation::Translator;
use tutti_ump::{Address, Group as UmpGroup, Message, Ump};
use tutti_units::{Bipolar, RoundFrom, Semitones};

use crate::{NoteControl, NoteEvent, NoteId, PerNoteState};

const CHANNELS: usize = 16;
const GROUPS: usize = 16;

/// The per-note controller of MPE's third dimension of control (M2-120 section
/// 4.5), the one a receiver makes of Control Change 74 on a Member.
const THIRD_DIMENSION: u8 = ControllerNumber::SOUND_CONTROLLER_5.get();

/// The Control Changes from Omni Off to Poly Mode On.
const OMNI_OFF: u8 = 124;

/// MIDI 2.0 in, MPE out: what an output edge runs for a device that has the
/// MIDI-CI MPE Profile enabled (M2-120), or that an app configured as MPE 1.1
/// (M1-100). The inverse of a receiver's MPE
/// translation, for the MIDI 2.0 and the MIDI 1.0 Protocol alike: its output is
/// MIDI 2.0 Channel Voice, which [`Message::to_midi1`](tutti_ump::Message::to_midi1)
/// makes MIDI 1.0.
///
/// A Group with no zone, and a channel in none, passes unchanged. In a zone
/// ([`set_profile`](Self::set_profile), [`set_mpe11`](Self::set_mpe11)):
///
/// - **A note takes a Member Channel of its own** while one plays none: the one
///   idle longest. With none idle it shares one that does not play its key, if
///   there is one: the one that plays the fewest notes, and of those was given a
///   note longest ago (section 3.6.1 leaves the choice to the sender). Any
///   channel of the zone is a source of notes, the Manager too.
/// - **A Member's Pitch Bend is the whole bend of its note**: the source
///   channel's Pitch Bend over its Pitch Bend Sensitivity (RPN 0/0), the Per-Note
///   Pitch Bend over its (RPN 0/7), and the pitch a Note On attribute or
///   Registered Per-Note Controller 3 gives ([`PerNoteState`] has the rules of
///   those), over the one bend range of the zone (section 3.5). A bend past the
///   range is sent as the range's end. Nothing is sent as the Manager's Pitch
///   Bend, which would move the notes of every source channel.
/// - **A Member's Channel Pressure** is the greater of its note's and its
///   source channel's; its **Control Change 74** is its note's (Assignable
///   Per-Note Controller 74, section 4.5), else its source channel's, else the
///   centre. Each is sent before the Note On (section 5) and as it changes, in
///   the form the zone's receiver declared ([`Features`], section 3.7): the
///   bipolar Registered Controller of [`ExpressionController`] when it supports that,
///   never together with the Control Change form (section 4.9), the Control
///   Change form when it supports only that, and not at all when it uses
///   neither. Pitch Bend is sent when the receiver uses it. A source's bipolar
///   Registered Controller is read as the control it stands for.
/// - **The bend range** is the widest Per-Note Pitch Bend Sensitivity of the
///   zone's source channels, at least the range the zone was set with, whole
///   semitones up to 96. A Profile zone is sent it on the Manager (section 3.5);
///   an MPE 1.1 zone on every Member Channel (M1-100 section 2.2.5), and the
///   Manager's own range is never sent.
/// - **Every other message** is sent on the Manager Channel as it is, when the
///   Manager is its source (section 4.1). From a Member nothing is sent: it would
///   act on one source channel of many, and the zone has one Manager. Its All
///   Sound Off and All Notes Off are the Note Offs of its notes.
/// - **Never sent**: Control Changes 124 to 127 (section 4.7) and the per-note
///   controllers MPE has no message for (section 4.11).
///
/// On a Member that plays several notes the last change of any of them is what
/// the channel holds; a note that joins one changes nothing on it.
///
/// For a control thread: it allocates. What was fed and then not sent is undone
/// by a clone made before.
#[derive(Clone, Debug)]
pub struct Sender {
    /// Reads a source's MIDI 1.0 messages, whose controllers are runs of several.
    translator: Box<Translator>,
    /// What each channel of each Group was told, in a zone or not.
    sources: Box<[[Source; CHANNELS]; GROUPS]>,
    groups: [GroupState; GROUPS],
}

impl Default for Sender {
    fn default() -> Self {
        Self::new()
    }
}

impl Sender {
    /// A sender with no zone, which passes everything.
    #[must_use]
    pub fn new() -> Self {
        Self {
            translator: Box::new(Translator::new()),
            sources: Box::new([[Source::DEFAULT; CHANNELS]; GROUPS]),
            groups: [const { GroupState::NONE }; GROUPS],
        }
    }

    /// Takes `zones` as the MPE Profile zones enabled on `group`. The notes of a
    /// zone that went, or whose channels changed, are forgotten, since the
    /// receiver stops them (M2-120 section 3.3); a zone that stays keeps its
    /// notes, whatever its range, response or features. A zone's bend range is
    /// sent before its first note.
    ///
    /// While a Group has Profile zones the MPE 1.1 zones of
    /// [`set_mpe11`](Self::set_mpe11) are kept and not used; once the Profile
    /// zones go they apply, and their Configuration Messages are sent ahead of
    /// the next packet fed on the Group. The receiver's MPE 1.1 configuration
    /// is not known once a Profile was enabled, so each zone is sent one.
    pub fn set_profile(&mut self, group: UmpGroup, zones: Option<ZoneSet<profile_mpe::Zone>>) {
        let state = &mut self.groups[group.index()];
        state.profile = zones;
        state.unconfirmed |= zones.is_some() && state.configured.is_some();
        self.apply(group);
    }

    /// Takes `zones` as the MPE 1.1 zones (M1-100) an app chose for `group`, and
    /// calls `out` at once with the MPE Configuration Message of each zone that
    /// starts or changes its Member Channels (section 2.2.1), and with one that
    /// has no Member Channels for each zone that goes. The notes of a zone that
    /// went, or whose channels changed, are forgotten, since the receiver ends
    /// them (section 2.2.3); a zone that stays keeps its notes and is sent no
    /// message. A zone's Member range is sent before its first note, as a
    /// Profile zone's is. While the Group has Profile zones
    /// ([`set_profile`](Self::set_profile)) these zones are kept and nothing is
    /// sent.
    pub fn set_mpe11(
        &mut self,
        group: UmpGroup,
        zones: Option<Mpe11Zones>,
        mut out: impl FnMut(Ump),
    ) {
        self.groups[group.index()].mpe11 = zones;
        self.apply(group);
        self.configure(group, &mut out);
    }

    /// Takes the zones `group` runs from the zones it was given.
    fn apply(&mut self, group: UmpGroup) {
        let sources = &self.sources[group.index()];
        let state = &mut self.groups[group.index()];
        match state.zones() {
            None => state.zoned = None,
            Some(zones) => state
                .zoned
                .get_or_insert_with(|| Box::new(Zoned::new(zones)))
                .set(zones, sources),
        }
    }

    /// The receiver of `group` may not hold the MPE 1.1 zones it was sent (a
    /// Configuration Message the device refused): ahead of the next packet fed
    /// on the Group each side is sent its zone again, or no zone, and the
    /// notes of the Group's zones are forgotten, since the receiver ends them
    /// (M1-100 section 2.2.3).
    pub fn resend_configuration(&mut self, group: UmpGroup) {
        self.groups[group.index()].unconfirmed = true;
    }

    /// Calls `out` with the MPE Configuration Messages that take what the
    /// receiver of `group` was configured with to the MPE 1.1 zones in use.
    /// Nothing is sent while the Group has Profile zones.
    fn configure(&mut self, group: UmpGroup, out: &mut impl FnMut(Ump)) {
        let state = &mut self.groups[group.index()];
        if state.profile.is_some() {
            return;
        }
        let wanted = state.mpe11;
        let unconfirmed = core::mem::take(&mut state.unconfirmed);
        if unconfirmed {
            configuration_messages(None, wanted, group, out);
            state.zoned = None;
        } else {
            configuration_messages(Some(state.configured), wanted, group, out);
        }
        state.configured = wanted;
        if unconfirmed {
            self.apply(group);
        }
    }

    /// The receiver may hold other values than it was told: each Member is told
    /// its own again at its next change or note, and each zone its bend range.
    pub fn resend(&mut self) {
        for zoned in self.groups.iter_mut().filter_map(|g| g.zoned.as_mut()) {
            zoned.resend();
        }
    }

    /// Calls `out` with each message `packet` becomes, in the order to send
    /// them, and returns whether MPE carries it: `false` for a message of a
    /// zone that is never sent, which calls `out` with nothing. One that is
    /// carried may call it with nothing too, when it changes no sounding
    /// note. A packet that is not channel voice, or is of a channel in no
    /// zone, is itself; in a zone a MIDI 1.0 message takes the rules of the
    /// MIDI 2.0 one it means ([`Translator`]).
    pub fn feed(&mut self, packet: Ump, mut out: impl FnMut(Ump)) -> bool {
        let Ok(Message::Midi1ChannelVoice(address, _) | Message::Midi2ChannelVoice(address, _)) =
            packet.decode()
        else {
            out(packet);
            return true;
        };
        let meant = match self.translator.push(packet).map(Ump::decode) {
            Some(Ok(Message::Midi2ChannelVoice(_, voice))) => Some(voice),
            _ => None,
        };
        self.configure(address.group, &mut out);
        let sources = &mut self.sources[address.group.index()];
        let source = &mut sources[address.channel.index()];
        let meant =
            meant.map(|voice| ExpressionController::control_change_form(source.absolute(voice)));
        if let Some(voice) = meant {
            source.observe(voice);
        }
        let zoned = self.groups[address.group.index()].zoned.as_mut();
        let Some((zone, zoned)) = zoned.and_then(|z| Some((z.zone_of(address.channel)?, z))) else {
            out(packet);
            return true;
        };
        let mut send = sender(address.group, &mut out);
        meant.is_none_or(|voice| zoned.route(&zone, sources, address.channel, voice, &mut send))
    }
}

/// What one Group was given and runs.
#[derive(Clone, Debug)]
struct GroupState {
    /// The MPE Profile zones a device enabled, which take precedence.
    profile: Option<ZoneSet<profile_mpe::Zone>>,
    /// The MPE 1.1 zones an app chose.
    mpe11: Option<Mpe11Zones>,
    /// The MPE 1.1 zones the receiver was sent Configuration Messages for.
    configured: Option<Mpe11Zones>,
    /// The receiver may not hold `configured`: the next configuration tells
    /// each side what it is.
    unconfirmed: bool,
    /// What plays in the zones in use, if there are any.
    zoned: Option<Box<Zoned>>,
}

impl GroupState {
    const NONE: Self = Self {
        profile: None,
        mpe11: None,
        configured: None,
        unconfirmed: false,
        zoned: None,
    };

    /// The zones in use: the Profile's, else the MPE 1.1 ones.
    fn zones(&self) -> Option<Zones> {
        match (self.profile, self.mpe11) {
            (Some(zones), _) => Some(Zones::new(zones.zones().map(Zone::from))),
            (None, Some(zones)) => Some(Zones::new(zones.zones().map(Zone::from))),
            (None, None) => None,
        }
    }
}

/// How a zone was configured, which decides where its bend range goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// By the MPE Profile: the one range of the zone is sent on the Manager
    /// (M2-120 section 3.5).
    Profile,
    /// By an MPE Configuration Message: the range is the Members', sent on
    /// each Member Channel (M1-100 section 2.2.5).
    Mpe11,
}

/// A zone of either kind, as the sender runs it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Zone {
    kind: Kind,
    /// The Manager Channel (MPE 1.1's Master).
    manager: MidiChannel,
    members: Set<MidiChannel>,
    /// The bend range the zone starts with.
    range: Semitones,
    /// What its receiver declared.
    features: Features,
}

impl From<profile_mpe::Zone> for Zone {
    fn from(zone: profile_mpe::Zone) -> Self {
        Self {
            kind: Kind::Profile,
            manager: zone.manager(),
            members: zone.span().member_channels().collect(),
            range: zone.range().range(),
            features: zone.features(),
        }
    }
}

impl From<&tutti_mpe::Zone> for Zone {
    /// MPE 1.1 has no Pitch Bend, Channel Pressure or third dimension forms
    /// to declare: the zone has the default features.
    fn from(zone: &tutti_mpe::Zone) -> Self {
        let configuration = zone.configuration();
        let member = configuration.lowest_member_channel();
        Self {
            kind: Kind::Mpe11,
            manager: configuration.manager_channel(),
            members: configuration.member_channels().collect(),
            range: zone.pitch_bend_sensitivity(member).range(),
            features: Features::default(),
        }
    }
}

impl Zone {
    /// What a zone keeps its notes by: another range or other features do not
    /// stop them (M2-120 section 3.3, M1-100 section 2.2.3).
    fn channels(&self) -> (Kind, MidiChannel, Set<MidiChannel>) {
        (self.kind, self.manager, self.members)
    }

    /// The channels the zone's bend range is sent on.
    fn range_channels(&self) -> impl Iterator<Item = MidiChannel> + use<> {
        let manager = (self.kind == Kind::Profile).then_some(self.manager);
        let members = (self.kind == Kind::Mpe11).then_some(self.members);
        manager
            .into_iter()
            .chain(members.into_iter().flat_map(Set::into_iter))
    }
}

/// The MPE Configuration Messages (M1-100 section 2.2.1) in `group` that take a
/// receiver configured with the zones `had` to `want`, the ones that turn a zone
/// off first, then the lower zone's before the upper's: a zone that takes the
/// channels of one that goes never overlaps it. `had` is `None` when what the
/// receiver has is not known, and each side is then told what it is.
fn configuration_messages(
    had: Option<Option<Mpe11Zones>>,
    want: Option<Mpe11Zones>,
    group: UmpGroup,
    out: &mut impl FnMut(Ump),
) {
    let members = |zones: Option<Mpe11Zones>, side| -> Option<MemberCount> {
        let zone = *zones?.zone(side)?;
        Some(zone.configuration().member_count())
    };
    let messages = [Side::Lower, Side::Upper].map(|side| {
        let want = members(want, side);
        if had.is_some_and(|had| members(had, side) == want) {
            return None;
        }
        Some(match want {
            Some(count) => mcm::Message::Configure(Configuration::new(side, count)),
            None => mcm::Message::Deactivate(side),
        })
    });
    let off = messages
        .into_iter()
        .flatten()
        .filter(|m| matches!(m, mcm::Message::Deactivate(_)));
    let on = messages
        .into_iter()
        .flatten()
        .filter(|m| matches!(m, mcm::Message::Configure(_)));
    for message in off.chain(on) {
        let (channel, rpn, data) = message.into();
        let voice = ChannelVoice::RegisteredController {
            controller: rpn,
            value: ControlValue::from(data),
        };
        out(Message::midi2(Address { group, channel }, voice).into());
    }
}

/// The zone each channel of a Group is in.
#[derive(Clone, Copy, Debug)]
struct Zones([Option<Zone>; CHANNELS]);

impl Zones {
    fn new(zones: impl Iterator<Item = Zone>) -> Self {
        let mut by_channel = [None; CHANNELS];
        for zone in zones {
            let channels = core::iter::once(zone.manager).chain(zone.members);
            for channel in channels {
                by_channel[channel.index()] = Some(zone);
            }
        }
        Self(by_channel)
    }

    fn of(&self, channel: MidiChannel) -> Option<&Zone> {
        self.0[channel.index()].as_ref()
    }
}

/// Sends a MIDI 2.0 message on a channel of `group` through `out`.
fn sender(group: UmpGroup, out: &mut impl FnMut(Ump)) -> impl FnMut(MidiChannel, ChannelVoice) {
    move |channel, voice| out(Message::midi2(Address { group, channel }, voice).into())
}

/// What a source channel was last told of what its notes take from it.
#[derive(Clone, Copy, Debug)]
struct Source {
    bend: BendValue,
    /// Pitch Bend Sensitivity (RPN 0/0): semitones and cents.
    bend_range: DataEntry,
    /// Sensitivity of Per-Note Pitch Bend (RPN 0/7), Q7.25 semitones; `None`
    /// until told, which is the MPE Member default.
    note_range: Option<ControlValue>,
    pressure: ControlValue,
    brightness: Option<ControlValue>,
}

/// A Pitch Bend Sensitivity's data with its cents under 100, the excess
/// carried into the semitones.
fn normalized_range(data: DataEntry) -> DataEntry {
    let cents = u16::from(data.msb().get()) * 100 + u16::from(data.lsb().get());
    let cents = cents.min(12_799);
    let semitones = u8::try_from(cents / 100).unwrap_or(127);
    let rest = u8::try_from(cents % 100).unwrap_or(99);
    DataEntry::new(U7::masked(semitones), U7::masked(rest))
}

fn semitones_of(data: DataEntry) -> Semitones {
    Semitones::new(f64::from(data.msb().get()) + f64::from(data.lsb().get()) / 100.0)
}

impl Source {
    const DEFAULT: Self = Self {
        bend: BendValue::CENTER,
        bend_range: DataEntry::new(const { U7::new(2).unwrap() }, U7::MIN),
        note_range: None,
        pressure: ControlValue::MIN,
        brightness: None,
    };

    /// The word of the per-note sensitivity (RPN 0/7).
    fn note_range_word(&self) -> ControlValue {
        self.note_range.unwrap_or_else(|| {
            let default = tutti_mpe::Zone::MEMBER_CHANNEL_DEFAULT.to_data_entry();
            ControlValue::from(default)
        })
    }

    /// The per-note sensitivity (RPN 0/7) in semitones.
    fn note_semitones(&self) -> Semitones {
        Pitch::from_q7_25(self.note_range_word().get()).note_number()
    }

    /// `voice`, a change of a bend range by a delta as the range it makes
    /// (M2-104 section 7.4.8), which stops at either end.
    fn absolute(&self, voice: ChannelVoice) -> ChannelVoice {
        let ChannelVoice::RelativeRegisteredController { controller, data } = voice else {
            return voice;
        };
        let now = match controller {
            Rpn::PITCH_BEND_SENSITIVITY => ControlValue::from(self.bend_range),
            Rpn::SENSITIVITY_OF_PER_NOTE_PITCH_BEND => self.note_range_word(),
            _ => return voice,
        };
        ChannelVoice::RegisteredController {
            controller,
            value: ControlValue::new(now.get().saturating_add_signed(data)),
        }
    }

    fn observe(&mut self, voice: ChannelVoice) {
        match voice {
            ChannelVoice::PitchBend(value) => self.bend = value,
            ChannelVoice::ChannelPressure(value) => self.pressure = value,
            ChannelVoice::ControlChange {
                controller: ControllerNumber::SOUND_CONTROLLER_5,
                value,
            } => self.brightness = Some(value),
            ChannelVoice::ControlChange {
                controller: ControllerNumber::RESET_ALL_CONTROLLERS,
                ..
            } => {
                self.bend = BendValue::CENTER;
                self.pressure = ControlValue::MIN;
            }
            ChannelVoice::RegisteredController { controller, value } => {
                if controller == Rpn::PITCH_BEND_SENSITIVITY {
                    self.bend_range = normalized_range(DataEntry::from(value));
                } else if controller == Rpn::SENSITIVITY_OF_PER_NOTE_PITCH_BEND {
                    self.note_range = Some(value);
                }
            }
            _ => {}
        }
    }
}

/// A sounding note of a zone.
#[derive(Clone, Copy, Debug)]
struct Note {
    id: NoteId,
    source: MidiChannel,
    key: NoteNumber,
    /// The Member it plays on.
    member: MidiChannel,
    told: Told,
}

/// What a note was told of itself, apart from its channel.
#[derive(Clone, Copy, Debug)]
struct Told {
    /// Its sounding pitch from its key's.
    pitch: Semitones,
    pressure: ControlValue,
    brightness: Option<ControlValue>,
}

impl Told {
    const DEFAULT: Self = Self {
        pitch: Semitones::new(0.0),
        pressure: ControlValue::MIN,
        brightness: None,
    };
}

impl Note {
    /// The source channel and key, which no other sounding note has.
    fn at(&self) -> (MidiChannel, NoteNumber) {
        (self.source, self.key)
    }

    fn take(&mut self, control: NoteControl) {
        match control {
            NoteControl::Pitch(pitch) => {
                let from_key = pitch.note_number().get() - f64::from(self.key.get());
                self.told.pitch = Semitones::new(from_key);
            }
            NoteControl::Pressure(value) => self.told.pressure = value,
            NoteControl::Assignable(THIRD_DIMENSION, value)
            | NoteControl::Registered(RegisteredPerNoteController::SoundController5, value) => {
                self.told.brightness = Some(value);
            }
            NoteControl::Assignable(..) | NoteControl::Registered(..) => {}
        }
    }

    /// What the Member that plays this note of `source` is told, in a zone of `range`.
    fn expression(&self, source: &Source, range: Range) -> Expression {
        let Told {
            pitch,
            pressure,
            brightness,
        } = self.told;
        let channel = semitones_of(source.bend_range) * Bipolar::round_from(source.bend).get();
        let bend = (pitch + channel).get() / f64::from(range.0);
        Expression {
            bend: BendValue::round_from(Bipolar::clamped(bend)),
            pressure: pressure.max(source.pressure),
            brightness: brightness
                .or(source.brightness)
                .unwrap_or(ControlValue::CENTER),
        }
    }
}

/// The three values of a note an MPE Member carries.
#[derive(Clone, Copy, Debug)]
struct Expression {
    bend: BendValue,
    pressure: ControlValue,
    brightness: ControlValue,
}

/// A zone's bend range: whole semitones, 1 to 96 (M2-120 section 3.5 has devices
/// support up to 96, and send whole semitones).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Range(u8);

impl Range {
    /// The narrowest range that spans `range`.
    fn covering(range: Semitones) -> Self {
        Self(libm::ceil(range.get()).clamp(1.0, 96.0) as u8)
    }

    /// The range as a Pitch Bend Sensitivity's data.
    const fn data(self) -> DataEntry {
        DataEntry::new(U7::masked(self.0), U7::MIN)
    }
}

/// One Member Channel: what it plays and what it was last sent.
#[derive(Clone, Copy, Debug)]
struct Member {
    /// How many notes the channel plays.
    notes: u16,
    /// The tick the channel was last given a note: of the least loaded, the
    /// oldest takes the next note.
    started: u32,
    /// The tick the channel was last freed: the longest idle is reused first.
    released: u32,
    /// `None` for what the receiver was not told.
    bend: Option<BendValue>,
    pressure: Option<ControlValue>,
    brightness: Option<ControlValue>,
}

impl Member {
    const IDLE: Self = Self {
        notes: 0,
        started: 0,
        released: 0,
        bend: None,
        pressure: None,
        brightness: None,
    };

    /// Sends what of `expression` the channel does not hold yet, in the forms
    /// `features` says the receiver takes: what it does not use is not sent, and
    /// not kept either.
    fn tell(
        &mut self,
        channel: MidiChannel,
        expression: Expression,
        features: Features,
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) {
        let Expression {
            bend,
            pressure,
            brightness,
        } = expression;
        if features.pitch_bend == PitchBendSupport::PitchBendSupported
            && self.bend.replace(bend) != Some(bend)
        {
            send(channel, ChannelVoice::PitchBend(bend));
        }
        let third = (
            ExpressionController::ThirdDimensionOfControl,
            features.third_dimension_of_control,
        );
        Self::carry(&mut self.brightness, brightness, third, channel, send);
        let pressed = (ExpressionController::Pressure, features.channel_pressure);
        Self::carry(&mut self.pressure, pressure, pressed, channel, send);
    }

    /// Sends `value` of `expression` in the form `support` names when `sent` is
    /// not it already.
    fn carry(
        sent: &mut Option<ControlValue>,
        value: ControlValue,
        (expression, support): (ExpressionController, ControllerSupport),
        channel: MidiChannel,
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) {
        let Some(voice) = expression.form(support, value) else {
            return;
        };
        if sent.replace(value) != Some(value) {
            send(channel, voice);
        }
    }
}

/// One Group's zones and what plays in them.
#[derive(Clone, Debug)]
struct Zoned {
    zones: Zones,
    /// The bend range each zone's receiver was sent, by Manager Channel.
    ranges: [Option<Range>; CHANNELS],
    members: [Member; CHANNELS],
    notes: Vec<Note>,
    per_note: PerNoteState,
    tick: u32,
}

impl Zoned {
    fn new(zones: Zones) -> Self {
        Self {
            zones,
            ranges: [None; CHANNELS],
            members: [Member::IDLE; CHANNELS],
            notes: Vec::new(),
            per_note: PerNoteState::new(
                GroupsSpanned::MIN,
                tutti_mpe::Zone::MEMBER_CHANNEL_DEFAULT.range(),
            ),
            tick: 0,
        }
    }

    /// Takes `zones`, and what the channels were told outside a zone. The notes of a
    /// zone whose channels changed are forgotten.
    fn set(&mut self, zones: Zones, sources: &[Source; CHANNELS]) {
        let had = core::mem::replace(&mut self.zones, zones);
        // A zone is the same while it has its channels: another range or set of
        // features does not stop its notes.
        let channels = |zones: &Zones, channel| zones.of(channel).map(Zone::channels);
        let changed = |channel| channels(&had, channel) != channels(&zones, channel);
        while self.end(|n| changed(n.source)).is_some() {}
        for channel in MidiChannel::all() {
            if changed(channel) {
                self.ranges[channel.index()] = None;
                self.members[channel.index()] = Member::IDLE;
            } else if had.of(channel) != zones.of(channel) {
                // Another range or other forms: the zone's notes are told again in
                // them at its next event.
                self.ranges[channel.index()] = None;
                let member = &mut self.members[channel.index()];
                member.bend = None;
                member.pressure = None;
                member.brightness = None;
            }
            let value = sources[channel.index()].note_range_word();
            let controller = Rpn::SENSITIVITY_OF_PER_NOTE_PITCH_BEND;
            self.step(
                channel,
                ChannelVoice::RegisteredController { controller, value },
            );
        }
    }

    /// Takes the receiver to hold nothing it was told.
    fn resend(&mut self) {
        self.ranges = [None; CHANNELS];
        for member in &mut self.members {
            member.bend = None;
            member.pressure = None;
            member.brightness = None;
        }
    }

    /// The zone `channel` is in.
    fn zone_of(&self, channel: MidiChannel) -> Option<Zone> {
        self.zones.of(channel).copied()
    }

    /// The bend range of `zone`, which its sources need, sent on the channels
    /// that take it when the receiver has another.
    fn fit_range(
        &mut self,
        zone: &Zone,
        sources: &[Source; CHANNELS],
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) -> Range {
        let range = MidiChannel::all()
            .filter(|c| self.zone_of(*c) == Some(*zone))
            .map(|c| Range::covering(sources[c.index()].note_semitones()))
            .fold(Range::covering(zone.range), Range::max);
        let sent = &mut self.ranges[zone.manager.index()];
        if sent.replace(range) != Some(range) {
            let voice = ChannelVoice::RegisteredController {
                controller: Rpn::PITCH_BEND_SENSITIVITY,
                value: ControlValue::from(range.data()),
            };
            for channel in zone.range_channels() {
                send(channel, voice);
            }
        }
        range
    }

    /// Tells the Members of the notes of `zone` that `changed` what they now sound
    /// like, where it is not what they hold.
    fn tell(
        &mut self,
        zone: &Zone,
        sources: &[Source; CHANNELS],
        changed: impl Fn(&Note) -> bool,
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) {
        let zones = self.zones;
        let told = |note: &Note| zones.of(note.source) == Some(zone) && changed(note);
        if !self.notes.iter().any(told) {
            return;
        }
        let sent = self.ranges[zone.manager.index()];
        let range = self.fit_range(zone, sources, send);
        // A range the receiver did not have moves every note of the zone.
        let moved = sent != Some(range);
        let told = |note: &Note| told(note) || (moved && zones.of(note.source) == Some(zone));
        for note in &self.notes {
            if told(note) {
                let expression = note.expression(&sources[note.source.index()], range);
                let member = &mut self.members[note.member.index()];
                member.tell(note.member, expression, zone.features, send);
            }
        }
    }

    /// Ends the first note that is `ended` and returns it.
    fn end(&mut self, ended: impl Fn(&Note) -> bool) -> Option<Note> {
        let at = self.notes.iter().position(ended)?;
        let note = self.notes.remove(at);
        self.per_note.end(note.id);
        let member = &mut self.members[note.member.index()];
        member.notes -= 1;
        member.released = self.tick;
        Some(note)
    }

    /// The Member of `layout` a new note of `key` takes.
    fn pick(&self, zone: &Zone, key: NoteNumber) -> MidiChannel {
        let age = |tick: u32| Reverse(self.tick.wrapping_sub(tick));
        let plays = |member| {
            let mut notes = self.notes.iter();
            notes.any(|n| n.member == member && n.key == key)
        };
        zone.members
            .into_iter()
            .min_by_key(|c| match &self.members[c.index()] {
                idle if idle.notes == 0 => (false, 0, age(idle.released)),
                playing => (plays(*c), playing.notes, age(playing.started)),
            })
            // A zone has a Member at least.
            .unwrap_or(zone.manager)
    }

    /// Sends what `voice` of `source` becomes, and returns whether MPE carries it.
    fn route(
        &mut self,
        zone: &Zone,
        sources: &[Source; CHANNELS],
        source: MidiChannel,
        voice: ChannelVoice,
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) -> bool {
        let manager = source == zone.manager;
        match voice {
            ChannelVoice::NoteOn {
                note: key,
                velocity,
                attribute,
            } => {
                self.fit_range(zone, sources, send);
                let member = self.start(zone, sources, (source, key), voice, send);
                let voice = ChannelVoice::NoteOn {
                    note: key,
                    velocity,
                    // The Member's bend carries the pitch.
                    attribute: match attribute {
                        Attribute::Pitch7_9(_) => Attribute::NoAttributeData,
                        other => other,
                    },
                };
                send(member, voice);
            }
            ChannelVoice::NoteOff { note: key, .. } => {
                if let Some(ended) = self.end(|n| n.at() == (source, key)) {
                    send(ended.member, voice);
                }
            }
            ChannelVoice::AssignablePerNoteController { controller, .. }
                if controller != THIRD_DIMENSION =>
            {
                return false;
            }
            ChannelVoice::RegisteredPerNoteController { controller, .. }
                if !matches!(
                    controller,
                    MaybeReserved::Value(
                        RegisteredPerNoteController::SoundController5
                            | RegisteredPerNoteController::Pitch7_25
                    )
                ) =>
            {
                return false;
            }
            ChannelVoice::PerNotePitchBend { note: key, .. }
            | ChannelVoice::PolyPressure { note: key, .. }
            | ChannelVoice::AssignablePerNoteController { note: key, .. }
            | ChannelVoice::RegisteredPerNoteController { note: key, .. }
            | ChannelVoice::PerNoteManagement { note: key, .. } => {
                self.step(source, voice);
                self.tell(zone, sources, |n| n.at() == (source, key), send);
            }
            ChannelVoice::PitchBend(_) | ChannelVoice::ChannelPressure(_) => {
                self.tell(zone, sources, |n| n.source == source, send);
            }
            ChannelVoice::RegisteredController { controller, .. }
                if [
                    Rpn::PITCH_BEND_SENSITIVITY,
                    Rpn::SENSITIVITY_OF_PER_NOTE_PITCH_BEND,
                ]
                .contains(&controller) =>
            {
                self.step(source, voice);
                // Its range may have changed, for every note.
                self.tell(zone, sources, |_| true, send);
            }
            ChannelVoice::ControlChange { controller, .. } => match controller {
                ControllerNumber::SOUND_CONTROLLER_5 => {
                    self.tell(zone, sources, |n| n.source == source, send)
                }
                ControllerNumber::RESET_ALL_CONTROLLERS => {
                    self.reset_controllers(zone, sources, source, voice, send)
                }
                ControllerNumber::ALL_SOUND_OFF | ControllerNumber::ALL_NOTES_OFF if manager => {
                    // The receiver ends the notes of the whole zone.
                    send(source, voice);
                    let zones = self.zones;
                    while self.end(|n| zones.of(n.source) == Some(zone)).is_some() {}
                }
                ControllerNumber::ALL_SOUND_OFF | ControllerNumber::ALL_NOTES_OFF => {
                    while let Some(note) = self.end(|n| n.source == source) {
                        send(note.member, off(note.key));
                    }
                }
                // Omni Off, Omni On, Mono Mode On and Poly Mode On are sent on no
                // MPE Channel (M2-120 section 4.7).
                c if c.get() >= OMNI_OFF || !manager => return false,
                _ => send(source, voice),
            },
            _ if manager => send(source, voice),
            _ => return false,
        }
        true
    }

    /// Starts the note of the Note On `voice` of `at`, with what its Member needs
    /// sent ahead of it, and returns the Member.
    fn start(
        &mut self,
        zone: &Zone,
        sources: &[Source; CHANNELS],
        at: (MidiChannel, NoteNumber),
        voice: ChannelVoice,
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) -> MidiChannel {
        self.tick = self.tick.wrapping_add(1);
        let (source, key) = at;
        // The same key struck again ends its earlier note, and stays on its
        // Member.
        let again = self.end(|n| n.at() == at);
        if let Some(note) = again {
            send(note.member, off(key));
        }
        let member = again.map_or_else(|| self.pick(zone, key), |note| note.member);
        for event in self.per_note.step(Address::from(source), voice) {
            match *event {
                NoteEvent::Started { id, .. } => self.notes.push(Note {
                    id,
                    source,
                    key,
                    member,
                    told: Told::DEFAULT,
                }),
                event => take(&mut self.notes, event),
            }
        }
        let slot = &mut self.members[member.index()];
        let first = slot.notes == 0;
        slot.notes += 1;
        slot.started = self.tick;
        // On a channel that plays a note the values are that note's too.
        if first {
            self.tell(zone, sources, |n| n.at() == at, send);
        }
        member
    }

    /// Reads a per-note message of `source`.
    fn step(&mut self, source: MidiChannel, voice: ChannelVoice) {
        for event in self.per_note.step(Address::from(source), voice) {
            take(&mut self.notes, *event);
        }
    }

    /// Reset All Controllers (RP-015) of `source`, which [`Source`] has read.
    fn reset_controllers(
        &mut self,
        zone: &Zone,
        sources: &[Source; CHANNELS],
        source: MidiChannel,
        voice: ChannelVoice,
        send: &mut impl FnMut(MidiChannel, ChannelVoice),
    ) {
        for event in self.per_note.reset_pressure(Address::from(source)) {
            take(&mut self.notes, *event);
        }
        if source == zone.manager {
            send(source, voice);
            // The receiver reset the bend and pressure of the whole zone.
            for member in zone.members {
                let member = &mut self.members[member.index()];
                for state in ChannelState::RESET_ALL_CONTROLLERS {
                    match state.reset_value() {
                        Some(StateValue::PitchBend(bend)) => {
                            member.bend = Some(BendValue::from(bend));
                        }
                        Some(StateValue::ChannelPressure(pressure)) => {
                            member.pressure = Some(ControlValue::from(pressure));
                        }
                        Some(StateValue::Controller { .. }) | None => {}
                    }
                }
            }
            self.tell(zone, sources, |_| true, send);
        } else {
            self.tell(zone, sources, |n| n.source == source, send);
        }
    }
}

/// What `event` tells the note it names.
fn take(notes: &mut [Note], event: NoteEvent) {
    let (NoteEvent::Started { id, .. } | NoteEvent::Control { id, .. } | NoteEvent::Reset { id }) =
        event;
    let Some(note) = notes.iter_mut().find(|n| n.id == id) else {
        return;
    };
    match event {
        NoteEvent::Started { .. } => {}
        NoteEvent::Control { control, .. } => note.take(control),
        NoteEvent::Reset { .. } => note.told = Told::DEFAULT,
    }
}

/// The Note Off of `key` at no velocity.
fn off(key: NoteNumber) -> ChannelVoice {
    ChannelVoice::note_off(key, Velocity::MIN)
}
