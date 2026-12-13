//! The controllers a source leaves off their normal position, per [`GroupChannelIndex`].

use crate::{GroupChannelIndex, ReleaseError, note::key::switch_is_on};
use tutti_ump::{
    BendValue, ControlValue, ControllerNumber, Message, MidiGroup, Protocol, U7, U14, Ump, Voice1,
    Voice2,
};

/// The pedals, in bit order: the four RP-015 resets to 0 (sustain 64, portamento 65,
/// sostenuto 66, soft pedal 67) and Hold 2 (69), which holds notes as the sustain does.
const PEDALS: [ControllerNumber; 5] = [
    ControllerNumber::SUSTAIN,
    ControllerNumber::PORTAMENTO_SWITCH,
    ControllerNumber::SOSTENUTO,
    ControllerNumber::SOFT_PEDAL,
    ControllerNumber::HOLD_2,
];
/// The bit of the pitch bend in a lane's state; the pedals are bits 0 to 4.
const BEND: u8 = 5;
/// The bits of a lane's state that are off their normal position.
const HELD: u16 = 0x3f;

/// Which controllers are off their normal position, per [`GroupChannelIndex`]: the five
/// pedals and the pitch bend. 1 KiB, one `u16` per lane, and no
/// allocation; a caller that wants it off the stack boxes it.
///
/// A message is folded in with [`observe`](Self::observe): Reset All Controllers (CC 121)
/// forgets the lane's five pedals and its bend (RP-015 lists pedals 64 to 67 and the bend,
/// then sets "any other controllers that a device can respond to" to 0, which takes in Hold 2,
/// a hold switch); a pedal at or past
/// the middle of its range (MIDI 1.0 Detailed Specification, Control Change
/// messages: 0 to 63 off, 64 to 127 on; MIDI 2.0 the upper half of the 32-bit
/// range) or a bend off centre is held, and back at its normal position it is
/// let go. The message that returns each one to normal is what
/// [`releases`](Self::releases), [`release`](Self::release) and the other
/// releases hand out. A per-note controller (MIDI 2.0) ends with its note
/// (M2-104 section 7.4), so none is tracked.
///
/// A release a caller was refused can be owed: the controller stays held, marked,
/// until [`release_owed`](Self::release_owed) takes it; a new value for it forgets the mark.
///
/// ```
/// use tutti_midi_state::HeldControllers;
/// use tutti_ump::{ControllerNumber, Message, MidiChannel, U7, Ump, Voice1};
///
/// let ch = MidiChannel::new(2).unwrap();
/// let mut held = HeldControllers::new();
/// held.observe(Ump::from(Message::midi1(
///     ch,
///     Voice1::control_change(ControllerNumber::SUSTAIN, U7::new(127).unwrap()),
/// )));
/// assert_eq!(held.releases().count(), 1);
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct HeldControllers {
    /// The held bits in the low byte, and the ones whose release is owed in the
    /// high byte (the same bits).
    lanes: [u16; GroupChannelIndex::COUNT],
    /// How many controllers are held.
    len: u32,
    /// Some controller is owed: a block with no debt pays in one test.
    owed: bool,
}

impl Default for HeldControllers {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for HeldControllers {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HeldControllers")
            .field("held", &self.len)
            .field("owed", &self.owed)
            .finish_non_exhaustive()
    }
}

impl HeldControllers {
    /// Nothing held.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lanes: [0; GroupChannelIndex::COUNT],
            len: 0,
            owed: false,
        }
    }

    /// How many controllers are held.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Whether no controller is held.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether some release is owed ([`release_each`](Self::release_each) was refused).
    #[must_use]
    pub const fn has_owed_releases(&self) -> bool {
        self.owed
    }

    /// Forgets everything held.
    pub fn clear(&mut self) {
        self.lanes.fill(0);
        self.len = 0;
        self.owed = false;
    }

    /// Adds every controller `other` holds, and what it owes.
    pub fn union_with(&mut self, other: &Self) {
        for (a, b) in self.lanes.iter_mut().zip(&other.lanes) {
            *a |= b;
        }
        self.len = self.lanes.iter().map(|l| (l & HELD).count_ones()).sum();
        self.owed |= other.owed;
    }

    /// Folds in a message the source sent: a pedal or bend off its normal
    /// position is held, back at it is forgotten, and a new value supersedes a
    /// release still owed. Anything else changes nothing.
    #[inline]
    pub fn observe(&mut self, ump: Ump) {
        if let Ok(message) = ump.decode() {
            self.fold(message);
        }
    }

    /// [`observe`](Self::observe) for a packet already decoded.
    #[inline]
    pub(crate) fn fold(&mut self, message: Message) {
        let (protocol, address, fact) = match message {
            Message::Midi1(address, Voice1::ControlChange { controller, value }) => (
                Protocol::Midi1,
                address,
                Fact::Control(controller, value.into()),
            ),
            Message::Midi1(address, Voice1::PitchBend(b)) => {
                (Protocol::Midi1, address, Fact::Bend(b != U14::CENTER))
            }
            Message::Midi2(address, Voice2::ControlChange { controller, value }) => {
                (Protocol::Midi2, address, Fact::Control(controller, value))
            }
            Message::Midi2(address, Voice2::PitchBend(v)) => {
                (Protocol::Midi2, address, Fact::Bend(v != BendValue::CENTER))
            }
            _ => return,
        };
        let (bit, off_normal) = match fact {
            Fact::Control(controller, _) if controller == ControllerNumber::RESET_ALL => {
                self.reset_lane(GroupChannelIndex::at(protocol, address));
                return;
            }
            Fact::Control(controller, value) => match pedal_bit(controller) {
                Some(bit) => (bit, switch_is_on(value)),
                None => return,
            },
            Fact::Bend(off_centre) => (BEND, off_centre),
        };
        let lane = GroupChannelIndex::at(protocol, address);
        let state = &mut self.lanes[lane.index()];
        let was = *state >> bit & 1;
        *state &= !(0x101 << bit);
        *state |= u16::from(off_normal) << bit;
        self.len = self.len + u32::from(off_normal) - u32::from(was);
    }

    /// Forgets what `lane` holds that Reset All Controllers returned to its normal position:
    /// the pedals 64 to 67 and the pitch bend (RP-015), and Hold 2, one of RP-015's "other
    /// controllers that a device can respond to".
    fn reset_lane(&mut self, lane: GroupChannelIndex) {
        for bit in 0..=BEND {
            self.forget(lane, bit);
        }
    }

    /// The message that returns control `bit` of `lane` to its normal position.
    fn reset(lane: GroupChannelIndex, bit: u8) -> Ump {
        let address = lane.address();
        let pedal = PEDALS.get(usize::from(bit)).copied();
        // Each pedal returns to 0 (MIDI 1.0 Detailed Specification, Control
        // Change messages: CC 64 Damper Pedal (Sustain), CC 66 Sostenuto, CC 67
        // Soft Pedal, CC 69 Hold 2, each off at 0 to 63); the bend to its centre
        // (MIDI 1.0 Pitch Bend, 0x2000; MIDI 2.0, M2-104 section 7.4.7,
        // 0x80000000).
        let message = if lane.protocol() == Protocol::Midi2 {
            Message::Midi2(
                address,
                match pedal {
                    Some(controller) => Voice2::ControlChange {
                        controller,
                        value: ControlValue::MIN,
                    },
                    None => Voice2::PitchBend(BendValue::CENTER),
                },
            )
        } else {
            Message::Midi1(
                address,
                match pedal {
                    Some(controller) => Voice1::ControlChange {
                        controller,
                        value: U7::MIN,
                    },
                    None => Voice1::PitchBend(U14::CENTER),
                },
            )
        };
        Ump::from(message)
    }

    /// The held controllers' (lane, bit), in lane and bit order.
    fn held(&self) -> impl Iterator<Item = (GroupChannelIndex, u8)> + '_ {
        GroupChannelIndex::all()
            .zip(&self.lanes)
            .filter(|(_, state)| **state & HELD != 0)
            .flat_map(|(lane, &state)| {
                (0..=BEND)
                    .filter(move |bit| state >> bit & 1 != 0)
                    .map(move |bit| (lane, bit))
            })
    }

    /// The messages that return each held controller to its normal position,
    /// in lane and bit order.
    pub fn releases(&self) -> impl Iterator<Item = Ump> + '_ {
        self.held().map(|(lane, bit)| Self::reset(lane, bit))
    }

    fn forget(&mut self, lane: GroupChannelIndex, bit: u8) {
        let state = &mut self.lanes[lane.index()];
        self.len -= u32::from(*state >> bit & 1);
        *state &= !(0x101 << bit);
    }

    /// Hands `accept` the message that returns each controller that is held
    /// (all of `group`'s, or every Group's for `None`) to its normal position,
    /// in lane and bit order, and forgets the ones it takes (`true`). Stops at
    /// the first `accept` refuses (`false`): that one and the rest stay held.
    /// Allocates nothing.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when `accept` refused one, with how many it took first.
    pub fn release(
        &mut self,
        group: Option<MidiGroup>,
        mut accept: impl FnMut(Ump) -> bool,
    ) -> Result<(), ReleaseError> {
        if self.len == 0 {
            return Ok(());
        }
        let mut taken = 0;
        for lane in GroupChannelIndex::all() {
            if group.is_some_and(|g| lane.address().group != g) {
                continue;
            }
            for bit in 0..=BEND {
                if self.lanes[lane.index()] >> bit & 1 == 0 {
                    continue;
                }
                if !accept(Self::reset(lane, bit)) {
                    return Err(ReleaseError::new(taken));
                }
                self.forget(lane, bit);
                taken += 1;
            }
        }
        Ok(())
    }

    /// Hands `send` the message that returns each held controller to its normal
    /// position, in lane and bit order, with whether its release was already owed:
    /// `true` forgets it, `false` leaves it held and owed to
    /// [`release_owed`](Self::release_owed). `send` is called for every held controller, so it
    /// can count the ones it did not try. Allocates nothing.
    pub fn release_each(&mut self, mut send: impl FnMut(Ump, bool) -> bool) {
        if self.len == 0 {
            return;
        }
        for lane in GroupChannelIndex::all() {
            for bit in 0..=BEND {
                let state = self.lanes[lane.index()];
                if state >> bit & 1 == 0 {
                    continue;
                }
                if send(Self::reset(lane, bit), state >> (8 + bit) & 1 != 0) {
                    self.forget(lane, bit);
                } else {
                    self.lanes[lane.index()] |= 0x100 << bit;
                    self.owed = true;
                }
            }
        }
    }

    /// Hands `send` the message of each owed release, in lane and bit order, and
    /// forgets the ones it takes (`true`). Stops at the first it refuses
    /// (`false`): that one and the rest stay owed. Allocates nothing.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when `send` refused one, with how many it took first.
    pub fn release_owed(&mut self, mut send: impl FnMut(Ump) -> bool) -> Result<(), ReleaseError> {
        if !self.owed {
            return Ok(());
        }
        let mut taken = 0;
        let mut left = false;
        for lane in GroupChannelIndex::all() {
            for bit in 0..=BEND {
                if self.lanes[lane.index()] >> (8 + bit) & 1 == 0 {
                    continue;
                }
                if left || !send(Self::reset(lane, bit)) {
                    left = true;
                } else {
                    self.forget(lane, bit);
                    taken += 1;
                }
            }
        }
        self.owed = left;
        if left {
            Err(ReleaseError::new(taken))
        } else {
            Ok(())
        }
    }
}

/// What a channel voice message of either protocol says that a held controller needs.
enum Fact {
    Control(ControllerNumber, ControlValue),
    /// The pitch bend, and whether it is off centre.
    Bend(bool),
}

fn pedal_bit(controller: ControllerNumber) -> Option<u8> {
    PEDALS
        .iter()
        .position(|&p| p == controller)
        .map(|i| i as u8)
}
