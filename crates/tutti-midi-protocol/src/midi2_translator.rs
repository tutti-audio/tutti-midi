//! The stateful MIDI 1.0 to MIDI 2.0 translation of M2-104 Appendix D.3: the
//! [`Midi2Translator`] an input edge runs once.

use crate::address_index;
use tutti_ump::{
    Address, Attribute, Bank, ControlValue, ControllerNumber, Message, MidiChannel, MidiGroup,
    NoteVelocity, Nrpn, Rpn, U7, U14, Ump, Voice1, Voice2,
};

/// Every channel of every group.
const SLOTS: usize = (MidiGroup::MAX.index() + 1) * (MidiChannel::MAX.index() + 1);

/// Which kind of parameter the channel last selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    /// None selected, or the Null Function.
    #[default]
    None,
    Registered,
    Assignable,
}

/// One channel's assembly state.
#[derive(Clone, Copy, Debug)]
struct Channel {
    /// The registered and the assignable number, each kept whole: a select of
    /// one half keeps the other half as last selected.
    rpn: Rpn,
    nrpn: Nrpn,
    kind: Kind,
    /// The Data Entry MSB of the selected parameter, once one has arrived.
    msb: Option<U7>,
    /// A Data Entry MSB that has not been sent yet.
    pending: bool,
    /// A Data Entry LSB that arrived before any MSB of this parameter.
    early_lsb: Option<U7>,
    /// The Bank Select halves as last sent.
    bank_msb: U7,
    bank_lsb: U7,
    /// Whether a Bank Select has arrived since [`new`](Midi2Translator::new) or
    /// the last reset: the bank is valid from then on (D.3.4).
    bank_set: bool,
    /// The low 7 bits a High Resolution Velocity Prefix (CC 88) gave the next
    /// Note On or Note Off on this channel.
    velocity_low: Option<U7>,
}

/// MIDI 1.0 in, MIDI 2.0 out: the translation an input edge runs once, so
/// what follows it carries MIDI 2.0 channel voice messages only.
///
/// State is kept per group and channel, and the group is kept. What it does
/// (M2-104 Appendix D.3):
///
/// - **A stateless message** is converted by `Voice2::from`: velocity, pressure, Control
///   Change and Pitch Bend values scaled Min-Center-Max (M2-115 section 3),
///   and a Note On at velocity 0 is a Note Off at release velocity `0x8000`.
/// - **An RPN or NRPN run** (CC 101 and 100, or 99 and 98, then Data Entry CC
///   6 and 38) is one Registered or Assignable Controller. The parameter
///   selects and the Data Entry are absorbed; the controller is sent on the
///   triggers of D.3.3 only: a CC 38, a later CC 6, or a new parameter select.
///   The latest CC 6 is held across selects (D.3.3: the translation "shall hold
///   the latest values for controllers CC 6, 98, 99, 100, and 101"), so a CC 38
///   after a new select pairs with it. A CC 6 waits for a trigger, with an LSB of 0
///   if none follows; a CC 38 before any CC 6 has arrived waits for the CC 6 and is
///   sent with it. The data is the
///   14-bit `MSB << 7 | LSB`, zero-extended to 32 bits for registered
///   controllers of any bank whose index is 0 to 31 (M2-115 section 4.1: their
///   halves are two fields, pitch bend sensitivity's semitones and cents for
///   one) and scaled Min-Center-Max for every other. A select of one half keeps the
///   other half as last selected, separately for RPN and NRPN. The Null
///   Function (`7F 7F`) ends the run and is not translated: Data Entry after
///   it is dropped. So does Reset All Controllers (CC 121, RP-015), which
///   passes on as a Control Change, drops what the run had not sent and the held CC 6, and sets
///   both halves of both numbers to null (127), so a later select of one half
///   pairs with a null other.
/// - **A High Resolution Velocity Prefix** (CC 88, CA-031) is absorbed and
///   becomes the low 7 bits of the next Note On or Note Off's 14-bit velocity
///   on that channel (the Note's byte is the high 7), scaled Min-Center-Max to
///   the 16 bits; the prefix is then cleared. A Note On at velocity 0 is the
///   Note Off it always was, and the prefix has no effect on it. M2-104 section
///   7.4.6 forbids CC 88 as a High Resolution Velocity prefix in the
///   MIDI 2.0 Protocol: this is the MIDI 1.0 input edge, which is the one
///   place a prefix can arrive, so the fold is here and a CC 88 never reaches
///   a receiver.
/// - **Bank Select** (CC 0 and 32) is absorbed and rides on the channel's next
///   Program Change as its bank. The halves are kept across Program Changes,
///   so a lone CC 32 pairs with the CC 0 last sent (0 if never). The bank is
///   valid from the first Bank Select on (D.3.4: the Program Change includes
///   "the current valid Bank Select values"): every later Program Change
///   carries it until a Bank Select changes it, and one before any carries no
///   bank.
/// - **A MIDI 2.0 Control Change of CC 0, 6, 32, 38 or 98 to 101** is
///   dropped, and returns `None`: the MIDI 2.0 Protocol has the Program Change,
///   Registered Controller and Assignable Controller messages for what they
///   carry, and a receiver ignores them (M2-104 section 7.4.6).
/// - **Every other packet** passes through unchanged: a MIDI 2.0 message (a
///   Note On at velocity 0 stays a Note On), system, SysEx, Flex Data, UMP
///   Stream, utility, and a packet no definition covers. Data Increment and
///   Decrement (CC 96 and 97) stay Control Changes: M2-104 D.3.3 has
///   them translated to Control Change messages in the MIDI 2.0 Protocol, with
///   no RPN/NRPN function there and no translation to Relative Registered
///   Controller or Relative Assignable Controller messages. (RP-018's rule, that a MIDI 1.0
///   receiver applies them to the selected parameter, has no receiver in
///   tutti: every one takes MIDI 2.0.)
///
/// A CC 6 with no CC 38 after it waits for a trigger, which a stream that ends
/// never sends: [`flush`](Self::flush) sends what is still waiting. A clip's
/// loader calls it once the clip is read, so a file that sets a range with a CC
/// 6 alone and nothing after keeps it. A live input has no end, and the
/// short timeout after a CC 6 that D.3.3 allows translators is not built: it would need a clock here, and a caller that has
/// one can call `flush` itself.
///
/// It allocates nothing and holds no clock. One translator serves one input
/// stream for its life: two streams through one would interleave their runs.
///
/// ```
/// use tutti_midi_protocol::Midi2Translator;
/// use tutti_ump::{Address, ControllerNumber, Message, MidiChannel, MidiGroup, U7, Ump, Voice1, Voice2};
///
/// let address = Address { group: MidiGroup::MIN, channel: MidiChannel::MIN };
/// let cc = |controller: u8, value: u8| {
///     Ump::from(Message::Midi1(address, Voice1::ControlChange {
///         controller: ControllerNumber::new(controller).unwrap(),
///         value: U7::new(value).unwrap(),
///     }))
/// };
/// let mut translator = Midi2Translator::new();
/// let mut out = Vec::new();
/// // Pitch bend sensitivity, 12 semitones: RPN 0/0, Data Entry 12 then 0.
/// for ump in [cc(101, 0), cc(100, 0), cc(6, 12), cc(38, 0)] {
///     out.extend(translator.translate(ump));
/// }
/// assert_eq!(out.len(), 1);
/// let Ok(Message::Midi2(_, Voice2::Registered { value, .. })) = out[0].decode() else {
///     unreachable!()
/// };
/// // Zero-extended: the semitones are the top 7 bits.
/// assert_eq!(value.get(), 12 << 25);
/// ```
#[derive(Clone, Debug)]
pub struct Midi2Translator {
    channels: [Channel; SLOTS],
}

impl Default for Midi2Translator {
    fn default() -> Self {
        Self::new()
    }
}

impl Midi2Translator {
    /// A translator with nothing selected on any channel.
    #[must_use]
    pub const fn new() -> Self {
        const ZERO: U7 = U7::new(0).unwrap();
        const EMPTY: Channel = Channel {
            rpn: Rpn::new(ZERO, ZERO),
            nrpn: Nrpn::new(ZERO, ZERO),
            kind: Kind::None,
            msb: None,
            pending: false,
            early_lsb: None,
            bank_msb: ZERO,
            bank_lsb: ZERO,
            bank_set: false,
            velocity_low: None,
        };
        Self {
            channels: [EMPTY; SLOTS],
        }
    }

    /// Forgets every selection, Data Entry and Bank Select, as at
    /// [`new`](Self::new). Nothing pending is sent.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// [`reset`](Self::reset) for the sixteen channels of `group` alone: a
    /// Group is a channel space of its own (M2-104 section 2.1.2), so a
    /// source's reset of one cable leaves the runs of the others as they were.
    pub fn reset_group(&mut self, group: MidiGroup) {
        let first = group.index() * (MidiChannel::MAX.index() + 1);
        let fresh = Self::new();
        let range = first..first + (MidiChannel::MAX.index() + 1);
        self.channels[range.clone()].copy_from_slice(&fresh.channels[range]);
    }

    /// Sends every run still waiting for a trigger, as its select, CC 6 or CC
    /// 38 would have, calling `out` with the channel's address and the packet
    /// (a CC 6 with no CC 38 is sent at LSB 0, a CC 38 with no CC 6 at MSB 0).
    /// Nothing else changes: the selections stay.
    pub fn flush(&mut self, mut out: impl FnMut(Address, Ump)) {
        let addresses = MidiGroup::all()
            .flat_map(|group| MidiChannel::all().map(move |channel| Address { group, channel }));
        for (address, channel) in addresses.zip(self.channels.iter_mut()) {
            flush(channel, &mut |voice| {
                out(address, Message::Midi2(address, voice).into());
            });
        }
    }

    /// The end of the stream: [`flush`](Self::flush), then the translator is
    /// gone. The offline caller's door (a clip's loader, which reads a whole
    /// stream and has no later packet to trigger a waiting run).
    pub fn finish(mut self, out: impl FnMut(Address, Ump)) {
        self.flush(out);
    }

    /// Translates one packet: `None` for an absorbed select, Data Entry or
    /// Bank Select that ends no run, or a MIDI 2.0 Control Change the Protocol
    /// ignores, and the packet it becomes otherwise (a
    /// select or a CC 6 that ends a run sends that run's controller, and is
    /// itself absorbed). Never more than one packet: a clip's loader puts the
    /// result in its source's place. A `Message` is accepted as its packet.
    pub fn translate(&mut self, packet: impl Into<Ump>) -> Option<Ump> {
        let ump = packet.into();
        let (address, voice) = match ump.decode() {
            Ok(Message::Midi1(address, voice)) => (address, voice),
            // The MIDI 2.0 Protocol has messages of its own for what these
            // controllers carry, and a receiver ignores them as Control Change
            // (M2-104 section 7.4.6).
            Ok(Message::Midi2(_, Voice2::ControlChange { controller, .. }))
                if controller.is_ignored_in_midi2() =>
            {
                return None;
            }
            _ => return Some(ump),
        };
        let channel = &mut self.channels[address_index(address)];
        let mut sent = None;
        let mut send = |voice: Voice2| {
            let first = sent.is_none();
            debug_assert!(first, "a translation sent a second packet");
            sent = Some(Message::Midi2(address, voice).into());
        };
        match voice {
            Voice1::ControlChange { controller, value } => {
                controller_change(channel, controller, value, &mut send);
            }
            Voice1::ProgramChange(program) => {
                let bank = channel.bank_set.then_some(Bank {
                    msb: channel.bank_msb,
                    lsb: channel.bank_lsb,
                });
                send(Voice2::ProgramChange { program, bank });
            }
            Voice1::NoteOn { note, velocity } if velocity.get() != 0 => send(Voice2::NoteOn {
                note,
                velocity: channel.velocity(velocity),
                attribute: Attribute::None,
            }),
            Voice1::NoteOff { note, velocity } => send(Voice2::NoteOff {
                note,
                velocity: channel.velocity(velocity),
                attribute: Attribute::None,
            }),
            other => {
                // A Note On at velocity 0 is a Note Off, and the prefix has no
                // effect on it (CA-031), but the Note On/Off it was for is parsed.
                if matches!(other, Voice1::NoteOn { .. }) {
                    channel.velocity_low = None;
                }
                send_plain(other, &mut send);
            }
        }
        sent
    }
}

impl Channel {
    /// The 16-bit velocity of a Note On or Off whose 7 high bits are `high`:
    /// with a pending High Resolution Velocity Prefix the 14-bit velocity
    /// (`high << 7 | prefix`) scaled Min-Center-Max; the prefix is then
    /// cleared (CA-031: the low 7 bits of the receiver's velocity register
    /// are cleared once the Note On or Note Off is parsed).
    fn velocity(&mut self, high: U7) -> NoteVelocity {
        match self.velocity_low.take() {
            Some(low) => NoteVelocity::from(U14::from_halves(high, low)),
            None => NoteVelocity::from(high),
        }
    }
}

/// A Control Change on `channel`: absorbed into a run or a bank, or translated.
fn controller_change(
    channel: &mut Channel,
    controller: ControllerNumber,
    value: U7,
    send: &mut impl FnMut(Voice2),
) {
    match controller {
        ControllerNumber::RPN_MSB
        | ControllerNumber::RPN_LSB
        | ControllerNumber::NRPN_MSB
        | ControllerNumber::NRPN_LSB => {
            flush(channel, send);
            let is_msb = matches!(
                controller,
                ControllerNumber::RPN_MSB | ControllerNumber::NRPN_MSB
            );
            if matches!(
                controller,
                ControllerNumber::RPN_MSB | ControllerNumber::RPN_LSB
            ) {
                let rpn = &mut channel.rpn;
                *rpn = if is_msb {
                    Rpn::new(value, rpn.index())
                } else {
                    Rpn::new(rpn.bank(), value)
                };
                channel.kind = if rpn.is_null() {
                    Kind::None
                } else {
                    Kind::Registered
                };
            } else {
                let nrpn = &mut channel.nrpn;
                *nrpn = if is_msb {
                    Nrpn::new(value, nrpn.index())
                } else {
                    Nrpn::new(nrpn.bank(), value)
                };
                channel.kind = if nrpn.is_null() {
                    Kind::None
                } else {
                    Kind::Assignable
                };
            }
            channel.pending = false;
            channel.early_lsb = None;
        }
        ControllerNumber::DATA_ENTRY if channel.kind != Kind::None => {
            // A later CC 6 ends the run before it.
            if channel.pending {
                emit(channel, None, send);
            }
            channel.msb = Some(value);
            match channel.early_lsb.take() {
                Some(lsb) => emit(channel, Some(lsb), send),
                None => channel.pending = true,
            }
        }
        ControllerNumber::DATA_ENTRY_LSB if channel.kind != Kind::None => {
            if channel.msb.is_some() {
                emit(channel, Some(value), send);
            } else {
                channel.early_lsb = Some(value);
            }
        }
        // Data Entry with nothing selected, or after the Null Function.
        ControllerNumber::DATA_ENTRY | ControllerNumber::DATA_ENTRY_LSB => {}
        // RP-015: Reset All Controllers sets the RPN and NRPN to null. What a
        // run had not sent is dropped with it (sending it as well would make
        // two packets of one); the message itself goes on.
        ControllerNumber::RESET_ALL => {
            channel.rpn = Rpn::NULL;
            channel.nrpn = Nrpn::NULL;
            channel.kind = Kind::None;
            channel.msb = None;
            channel.pending = false;
            channel.early_lsb = None;
            send_plain(Voice1::ControlChange { controller, value }, send);
        }
        // CA-031: Bn 58 vv is the lower 7 bits of the next Note On or Note Off's
        // velocity on this channel. It is the MIDI 1.0 spelling of what the
        // 16-bit velocity carries, so it is absorbed (M2-104 section 7.4.6: CC 88 is not
        // used for High Resolution Velocity in the MIDI 2.0 Protocol).
        ControllerNumber::VELOCITY_PREFIX => channel.velocity_low = Some(value),
        ControllerNumber::BANK_SELECT => {
            channel.bank_msb = value;
            channel.bank_set = true;
        }
        ControllerNumber::BANK_SELECT_LSB => {
            channel.bank_lsb = value;
            channel.bank_set = true;
        }
        _ => send_plain(Voice1::ControlChange { controller, value }, send),
    }
}

/// Sends what a run that is ending has not sent: a CC 6 with no CC 38 after
/// it (LSB 0), or a CC 38 that never had a CC 6 (MSB 0).
fn flush(channel: &mut Channel, send: &mut impl FnMut(Voice2)) {
    if channel.kind == Kind::None {
        return;
    }
    if channel.pending {
        emit(channel, None, send);
    } else if let Some(lsb) = channel.early_lsb.take() {
        emit(channel, Some(lsb), send);
    }
}

/// Sends the MIDI 2.0 message a MIDI 1.0 voice message that needs no state means. A Control
/// Change a MIDI 2.0 receiver ignores is absorbed into a run or a bank before it reaches here,
/// so the conversion never refuses.
fn send_plain(voice: Voice1, send: &mut impl FnMut(Voice2)) {
    let converted = Voice2::try_from(voice);
    debug_assert!(
        converted.is_ok(),
        "an ignored Control Change reached send_plain"
    );
    if let Ok(voice) = converted {
        send(voice);
    }
}

/// Sends the selected parameter at the channel's held MSB (0 if none has arrived) and `lsb`
/// (0 if none).
fn emit(channel: &mut Channel, lsb: Option<U7>, send: &mut impl FnMut(Voice2)) {
    channel.pending = false;
    let half = |v: Option<U7>| v.unwrap_or(U7::MIN);
    let data = U14::from_halves(half(channel.msb), half(lsb));
    let voice = match channel.kind {
        Kind::None => return,
        Kind::Registered => {
            let controller = channel.rpn;
            Voice2::Registered {
                controller,
                value: ControlValue::from_registered(controller.index(), data),
            }
        }
        Kind::Assignable => Voice2::Assignable {
            controller: channel.nrpn,
            value: ControlValue::from(data),
        },
    };
    send(voice);
}

/// The channel voice message `ump` carries, as the MIDI 2.0 message it means
/// (M2-104 Appendix D.3: a MIDI 1.0 one is translated, so its Note On at velocity
/// 0 is a Note Off, while a MIDI 2.0 Note On at velocity 0 stays a Note On), or
/// `None` for any other packet, one [`Ump::decode`] cannot frame included. A MIDI 1.0 Control
/// Change that a MIDI 2.0 receiver ignores (Bank Select, Data Entry and the RPN and NRPN
/// selects, `tutti_ump::Voice2`'s `TryFrom<Voice1>`) is not a channel voice message here: a
/// [`Midi2Translator`] assembles them into the messages they stand for.
///
/// What an instrument reads: one match on [`Voice2`], whichever protocol the
/// packet was sent in.
#[inline]
#[must_use]
pub fn channel_voice(packet: impl Into<Ump>) -> Option<(Address, Voice2)> {
    match packet.into().decode().ok()? {
        Message::Midi1(address, voice) => Some((address, Voice2::try_from(voice).ok()?)),
        Message::Midi2(address, voice) => Some((address, voice)),
        _ => None,
    }
}
