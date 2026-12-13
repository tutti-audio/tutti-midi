//! The pedals and pitch bend a sender leaves away from rest, per [`GroupChannelIndex`].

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

/// What one lane (a [`GroupChannelIndex`]) holds, per control: which are tracked, and which of
/// those have a release the receiver refused. The one place that packs the two flags into a word.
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

/// The pedals and pitch bend that a sender has moved away from rest.
///
/// Five pedals (sustain 64, portamento 65, sostenuto 66, soft pedal 67 and Hold 2, 69) and the
/// pitch bend are tracked separately for each Group and Channel, in MIDI 1.0 and MIDI 2.0
/// packets. A pedal counts as down from the middle of its range upward (MIDI 1.0 Detailed
/// Specification, Control Change messages: 0 to 63 off, 64 to 127 on; MIDI 2.0 the upper half of
/// the 32-bit range) and a bend as moved when it is not centred. Reset All Controllers (CC 121)
/// clears the channel it arrives on (RP-015 lists pedals 64 to 67 and the bend, and sets "any
/// other controllers that a device can respond to" to 0, which takes in Hold 2). A per-note
/// controller (MIDI 2.0) ends with its note (M2-104 7.4), so none is tracked.
///
/// [`releases`](Self::releases) and [`release`](Self::release) give the messages that put each
/// tracked control back at rest. [`release_each`](Self::release_each) never forgets a control the
/// receiver refused: it marks that release as pending, and
/// [`release_pending`](Self::release_pending) sends it again. A new value from the sender cancels the
/// pending mark.
///
/// Storage is 1 KiB, one `u16` per Group and Channel, with no allocation; box it to keep it off
/// the stack.
///
/// # Examples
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

    /// Returns `true` if a release was refused by [`release_each`](Self::release_each) and has not
    /// been sent since (it is pending).
    #[must_use]
    pub const fn has_pending_releases(&self) -> bool {
        self.owed
    }

    /// Stops tracking every control and drops every pending release.
    pub fn clear(&mut self) {
        self.lanes.fill(LaneBits::default());
        self.len = 0;
        self.owed = false;
    }

    /// Also tracks every control `other` tracks, with its pending releases.
    pub fn union_with(&mut self, other: &Self) {
        for (a, b) in self.lanes.iter_mut().zip(&other.lanes) {
            *a = a.union(*b);
        }
        self.len = self.lanes.iter().map(|lane| lane.count_held()).sum();
        self.owed |= other.owed;
    }

    /// Updates the record from a message the sender transmitted: a pedal pressed or a bend moved
    /// off centre is tracked, one that returns to rest is not. A new value also cancels a pending
    /// release for that control. Any other message is ignored.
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

    /// Returns the messages that put each tracked pedal and pitch bend back at rest, in Group
    /// and Channel order.
    pub fn releases(&self) -> impl Iterator<Item = Ump> + '_ {
        self.held()
            .map(|(lane, control)| Self::reset(lane, control))
    }

    fn forget(&mut self, lane: GroupChannelIndex, control: u8) {
        let state = &mut self.lanes[lane.index()];
        self.len -= u32::from(state.held(control));
        state.set(control, false);
    }

    /// Passes `accept` the message that puts each tracked control back at rest (in `group`, or in
    /// every Group for `None`), in Group and Channel order, and stops tracking the ones it takes
    /// by returning `true`. The call stops at the first message `accept` refuses with `false`:
    /// that control and the rest stay tracked. This does not allocate.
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

    /// Calls `send(message, was_pending)` for every tracked control, in Group and Channel order.
    ///
    /// `was_pending` is `true` if an earlier call already failed to send that control's release.
    /// Return `true` when the message was sent: the control stops being tracked. Return `false`
    /// when it was not: the control stays tracked and its release is pending until
    /// [`release_pending`](Self::release_pending) sends it. Unlike [`release`](Self::release) this goes
    /// on after a refusal, so `send` can count the controls it did not try. This does not
    /// allocate.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_device::HeldControllers;
    /// use tutti_ump::Ump;
    ///
    /// let mut held = HeldControllers::new();
    /// held.observe(Ump::masked([0x20B0_407F, 0, 0, 0])); // sustain down, channel 0
    /// held.observe(Ump::masked([0x20B1_407F, 0, 0, 0])); // sustain down, channel 1
    ///
    /// // The receiver has no room: both releases stay pending.
    /// held.release_each(|_, _| false);
    /// assert!(held.has_pending_releases());
    /// assert_eq!(held.len(), 2);
    ///
    /// // Later it has room: both are sent and forgotten.
    /// let mut sent = Vec::new();
    /// held.release_pending(|ump| {
    ///     sent.push(ump);
    ///     true
    /// })
    /// .unwrap();
    /// assert_eq!(sent.len(), 2);
    /// assert!(held.is_empty());
    /// assert!(!held.has_pending_releases());
    /// ```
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

    /// Passes `send` the message of each pending release (one [`release_each`](Self::release_each)
    /// was refused), in Group and Channel order, and stops tracking the ones it takes by
    /// returning `true`. The call stops at the first `send` refuses with `false`: that one and
    /// the rest stay pending. This does not allocate.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when `send` refused one, with how many it took first.
    pub fn release_pending(
        &mut self,
        mut send: impl FnMut(Ump) -> bool,
    ) -> Result<(), ReleaseError> {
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

/// Returns `true` if `ump` puts a control [`HeldControllers`] tracks back at rest: one of its
/// pedals set below the middle of its range, the pitch bend set to its centre, or Reset All
/// Controllers (which returns every tracked control of its channel to rest), in either protocol.
pub(crate) fn returns_control_to_rest(ump: &Ump) -> bool {
    match ump.decode() {
        Ok(Message::Midi1ChannelVoice(
            _,
            channel_voice::ChannelVoice::ControlChange { controller, value },
        )) => {
            controller == ControllerNumber::RESET_ALL
                || pedal_bit(controller).is_some() && !ControlValue::from(value).is_on()
        }
        Ok(Message::Midi2ChannelVoice(
            _,
            midi2::ChannelVoice::ControlChange { controller, value },
        )) => {
            controller == ControllerNumber::RESET_ALL
                || pedal_bit(controller).is_some() && !value.is_on()
        }
        Ok(Message::Midi1ChannelVoice(_, channel_voice::ChannelVoice::PitchBend(bend))) => {
            bend == U14::CENTER
        }
        Ok(Message::Midi2ChannelVoice(_, midi2::ChannelVoice::PitchBend(bend))) => {
            bend == BendValue::CENTER
        }
        _ => false,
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
