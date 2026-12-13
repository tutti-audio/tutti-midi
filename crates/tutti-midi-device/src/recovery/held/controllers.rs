//! The controllers a source leaves off their normal position, per [`GroupChannelIndex`].

use crate::recovery::{GroupChannelIndex, ReleaseError};
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::{U7, U14, channel_voice};
use tutti_ump::channel_voice::{BendValue, ControlValue};
use tutti_ump::stream::Protocol;
use tutti_ump::{Message, MidiGroup, Ump, midi2};
use tutti_units::Messages;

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
/// How many controllers a lane holds: the pedals and the bend.
const CONTROLS: u8 = BEND + 1;

/// What one lane (a [`GroupChannelIndex`]) holds, per control: which are held, and which of
/// those have a release that is owed. The one place that packs the two flags into a word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct LaneBits(u16);

impl LaneBits {
    /// The bits of the held flags; the owed flags sit one byte above.
    const HELD: u16 = 0x3f;
    /// Where the owed flags start.
    const OWED_AT: u8 = 8;

    const fn held(self, control: u8) -> bool {
        self.0 >> control & 1 != 0
    }

    const fn owed(self, control: u8) -> bool {
        self.0 >> (Self::OWED_AT + control) & 1 != 0
    }

    const fn any_held(self) -> bool {
        self.0 & Self::HELD != 0
    }

    const fn count_held(self) -> u32 {
        (self.0 & Self::HELD).count_ones()
    }

    /// Sets whether `control` is held, and forgets an owed release of it.
    fn set(&mut self, control: u8, held: bool) {
        self.0 &= !(0x101 << control);
        self.0 |= u16::from(held) << control;
    }

    /// Marks the release of the held `control` owed.
    const fn owe(&mut self, control: u8) {
        self.0 |= 1 << (Self::OWED_AT + control);
    }

    const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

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
/// use tutti_midi_device::HeldControllers;
/// use tutti_midi1::controller::ControllerNumber;
/// use tutti_ump::{Message, Ump};
/// use tutti_midi1::{MidiChannel, U7, channel_voice};
///
/// let ch = MidiChannel::new(2).unwrap();
/// let mut held = HeldControllers::new();
/// held.observe(Ump::from(Message::midi1(
///     ch,
///     channel_voice::ChannelVoice::control_change(ControllerNumber::SUSTAIN, U7::new(127).unwrap()),
/// )));
/// assert_eq!(held.releases().count(), 1);
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct HeldControllers {
    /// What each lane holds and owes.
    lanes: [LaneBits; GroupChannelIndex::COUNT],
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
            lanes: [LaneBits(0); GroupChannelIndex::COUNT],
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
        self.lanes.fill(LaneBits::default());
        self.len = 0;
        self.owed = false;
    }

    /// Adds every controller `other` holds, and what it owes.
    pub fn union_with(&mut self, other: &Self) {
        for (a, b) in self.lanes.iter_mut().zip(&other.lanes) {
            *a = a.union(*b);
        }
        self.len = self.lanes.iter().map(|lane| lane.count_held()).sum();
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
            Message::Midi1ChannelVoice(
                address,
                channel_voice::ChannelVoice::ControlChange { controller, value },
            ) => (
                Protocol::Midi1,
                address,
                Fact::Control(controller, value.into()),
            ),
            Message::Midi1ChannelVoice(address, channel_voice::ChannelVoice::PitchBend(b)) => {
                (Protocol::Midi1, address, Fact::Bend(b != U14::CENTER))
            }
            Message::Midi2ChannelVoice(
                address,
                midi2::ChannelVoice::ControlChange { controller, value },
            ) => (Protocol::Midi2, address, Fact::Control(controller, value)),
            Message::Midi2ChannelVoice(address, midi2::ChannelVoice::PitchBend(v)) => {
                (Protocol::Midi2, address, Fact::Bend(v != BendValue::CENTER))
            }
            _ => return,
        };
        let (control, off_normal) = match fact {
            Fact::Control(controller, _) if controller == ControllerNumber::RESET_ALL => {
                self.reset_lane(GroupChannelIndex::at(protocol, address));
                return;
            }
            Fact::Control(controller, value) => match pedal_bit(controller) {
                Some(control) => (control, value.is_on()),
                None => return,
            },
            Fact::Bend(off_centre) => (BEND, off_centre),
        };
        let lane = GroupChannelIndex::at(protocol, address);
        let state = &mut self.lanes[lane.index()];
        let was = state.held(control);
        state.set(control, off_normal);
        self.len = self.len + u32::from(off_normal) - u32::from(was);
    }

    /// Forgets what `lane` holds that Reset All Controllers returned to its normal position:
    /// the pedals 64 to 67 and the pitch bend (RP-015), and Hold 2, one of RP-015's "other
    /// controllers that a device can respond to" ([`tutti_midi1::channel_mode::ResetAllControllers::CONTROLLERS`]).
    fn reset_lane(&mut self, lane: GroupChannelIndex) {
        for control in 0..CONTROLS {
            self.forget(lane, control);
        }
    }

    /// The message that returns `control` of `lane` to its normal position.
    fn reset(lane: GroupChannelIndex, control: u8) -> Ump {
        let address = lane.address();
        let pedal = PEDALS.get(usize::from(control)).copied();
        // Each pedal returns to 0 (MIDI 1.0 Detailed Specification, Control
        // Change messages: CC 64 Damper Pedal (Sustain), CC 66 Sostenuto, CC 67
        // Soft Pedal, CC 69 Hold 2, each off at 0 to 63); the bend to its centre
        // (MIDI 1.0 Pitch Bend, 0x2000; MIDI 2.0, M2-104 section 7.4.7,
        // 0x80000000).
        let message = if lane.protocol() == Protocol::Midi2 {
            Message::Midi2ChannelVoice(
                address,
                match pedal {
                    Some(controller) => midi2::ChannelVoice::ControlChange {
                        controller,
                        value: ControlValue::MIN,
                    },
                    None => midi2::ChannelVoice::PitchBend(BendValue::CENTER),
                },
            )
        } else {
            Message::Midi1ChannelVoice(
                address,
                match pedal {
                    Some(controller) => channel_voice::ChannelVoice::ControlChange {
                        controller,
                        value: U7::MIN,
                    },
                    None => channel_voice::ChannelVoice::PitchBend(U14::CENTER),
                },
            )
        };
        Ump::from(message)
    }

    /// The held controllers' (lane, control), in lane and control order.
    fn held(&self) -> impl Iterator<Item = (GroupChannelIndex, u8)> + '_ {
        GroupChannelIndex::all()
            .zip(&self.lanes)
            .filter(|(_, state)| state.any_held())
            .flat_map(|(lane, &state)| {
                (0..CONTROLS)
                    .filter(move |&control| state.held(control))
                    .map(move |control| (lane, control))
            })
    }

    /// The messages that return each held controller to its normal position,
    /// in lane and control order.
    pub fn releases(&self) -> impl Iterator<Item = Ump> + '_ {
        self.held()
            .map(|(lane, control)| Self::reset(lane, control))
    }

    fn forget(&mut self, lane: GroupChannelIndex, control: u8) {
        let state = &mut self.lanes[lane.index()];
        self.len -= u32::from(state.held(control));
        state.set(control, false);
    }

    /// Hands `accept` the message that returns each controller that is held
    /// (all of `group`'s, or every Group's for `None`) to its normal position,
    /// in lane and control order, and forgets the ones it takes (`true`). Stops at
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
        let mut taken = Messages::ZERO;
        for lane in GroupChannelIndex::all() {
            if group.is_some_and(|g| lane.address().group != g) {
                continue;
            }
            for control in 0..CONTROLS {
                if !self.lanes[lane.index()].held(control) {
                    continue;
                }
                if !accept(Self::reset(lane, control)) {
                    return Err(ReleaseError::new(taken));
                }
                self.forget(lane, control);
                taken += Messages::new(1);
            }
        }
        Ok(())
    }

    /// Hands `send` the message that returns each held controller to its normal
    /// position, in lane and control order, with whether its release was already owed:
    /// `true` forgets it, `false` leaves it held and owed to
    /// [`release_owed`](Self::release_owed). `send` is called for every held controller, so it
    /// can count the ones it did not try. Allocates nothing.
    pub fn release_each(&mut self, mut send: impl FnMut(Ump, bool) -> bool) {
        if self.len == 0 {
            return;
        }
        for lane in GroupChannelIndex::all() {
            for control in 0..CONTROLS {
                let state = self.lanes[lane.index()];
                if !state.held(control) {
                    continue;
                }
                if send(Self::reset(lane, control), state.owed(control)) {
                    self.forget(lane, control);
                } else {
                    self.lanes[lane.index()].owe(control);
                    self.owed = true;
                }
            }
        }
    }

    /// Hands `send` the message of each owed release, in lane and control order, and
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
        let mut taken = Messages::ZERO;
        let mut left = false;
        for lane in GroupChannelIndex::all() {
            for control in 0..CONTROLS {
                if !self.lanes[lane.index()].owed(control) {
                    continue;
                }
                if left || !send(Self::reset(lane, control)) {
                    left = true;
                } else {
                    self.forget(lane, control);
                    taken += Messages::new(1);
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
        .and_then(|i| u8::try_from(i).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tutti_midi1::channel_mode::{ControllerReset, ResetAllControllers};

    /// RP-015: Reset All Controllers returns every pedal a lane holds to 0, so a held pedal
    /// is forgotten on a reset.
    #[test]
    fn every_pedal_is_one_reset_all_controllers_sets_to_zero() {
        for pedal in PEDALS {
            assert_eq!(
                ResetAllControllers::controller(pedal),
                ControllerReset::Sets(U7::MIN),
                "{pedal:?}"
            );
        }
    }
}
