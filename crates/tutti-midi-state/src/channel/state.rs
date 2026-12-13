//! What a channel voice message does to the state of its channel.

use tutti_ump::byte_stream::receivers_ignore;
use tutti_ump::channel_voice::{BendValue, ControlValue};

use tutti_midi1::controller::{ControllerNumber, Nrpn, Rpn};

use tutti_midi1::channel_mode::ResetAllControllers;

use tutti_midi1::channel_voice;

use tutti_ump::{Message, midi2};

/// A channel mode: a command whose setting a receiver keeps, not a value a chase
/// restores. Each is one setting, the last message of its pair being the one in
/// force.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChannelMode {
    /// Local Control (CC 122).
    LocalControl,
    /// Omni Mode Off or On (CC 124, 125).
    Omni,
    /// Mono Mode On or Poly Mode On (CC 126, 127).
    MonoPoly,
}

/// The value of a controller, the channel pressure or the pitch bend: what a
/// Control Change, a Channel Pressure or a Pitch Bend sets, in MIDI 2.0 resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StateValue {
    /// A controller's value.
    Controller {
        /// The controller.
        controller: ControllerNumber,
        /// Its value.
        value: ControlValue,
    },
    /// The channel pressure.
    Pressure(ControlValue),
    /// The pitch bend.
    Bend(BendValue),
}

impl From<StateValue> for midi2::ChannelVoice {
    fn from(value: StateValue) -> Self {
        match value {
            StateValue::Controller { controller, value } => Self::control_change(controller, value),
            StateValue::Pressure(pressure) => Self::ChannelPressure(pressure),
            StateValue::Bend(bend) => Self::PitchBend(bend),
        }
    }
}

/// One value of a channel's state: what a receiver that joins late has to be told
/// to sound as the channel does.
///
/// The order is the order to tell them in: the program first (a
/// controller's meaning can depend on the patch), the parameters (a bend range
/// among them) before the bend they scale, then the controllers, the pressure and
/// the bend. The parameters go by their 14-bit number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChannelState {
    /// The program (MIDI 2.0: with its bank).
    Program,
    /// A Registered Parameter Number (MIDI 1.0 CC 101/100, MIDI 2.0 Registered
    /// Controller).
    Registered(Rpn),
    /// An Assignable (Non-Registered) Parameter Number (CC 99/98, Assignable
    /// Controller).
    Assignable(Nrpn),
    /// A controller's value.
    Controller(ControllerNumber),
    /// The channel pressure.
    Pressure,
    /// The pitch bend.
    Bend,
}

impl ChannelState {
    /// The states Reset All Controllers (CC 121) returns to a normal position (RP-015,
    /// Response to Reset All Controllers; M2-104 Appendix B.2 alike): the controllers of
    /// [`ResetAllControllers::CONTROLLERS`], the channel pressure and the pitch bend. Not
    /// the program, the bank, Volume, Pan, the effects and sound controllers, nor the
    /// parameters.
    pub const RESET_ALL_CONTROLLERS: [Self; ResetAllControllers::CONTROLLERS.len() + 2] = {
        const CONTROLLERS: [ControllerNumber; ResetAllControllers::CONTROLLERS.len()] =
            ResetAllControllers::CONTROLLERS;
        let mut all = [Self::Pressure; CONTROLLERS.len() + 2];
        let mut i = 0;
        while i < CONTROLLERS.len() {
            all[i] = Self::Controller(CONTROLLERS[i]);
            i += 1;
        }
        all[CONTROLLERS.len() + 1] = Self::Bend;
        all
    };

    /// The value that sets this state as Reset All Controllers does, or `None` for
    /// a state it keeps (exactly those not in
    /// [`RESET_ALL_CONTROLLERS`](Self::RESET_ALL_CONTROLLERS)): the controllers by
    /// [`ResetAllControllers::controller_value`], the pressure and the bend by
    /// [`ResetAllControllers::CHANNEL_PRESSURE`] and [`ResetAllControllers::PITCH_BEND`].
    #[must_use]
    pub fn reset_value(self) -> Option<StateValue> {
        match self {
            Self::Controller(controller) => {
                ResetAllControllers::controller_value(controller).map(|value| {
                    StateValue::Controller {
                        controller,
                        value: value.into(),
                    }
                })
            }
            Self::Pressure => Some(StateValue::Pressure(
                ResetAllControllers::CHANNEL_PRESSURE.into(),
            )),
            Self::Bend => Some(StateValue::Bend(ResetAllControllers::PITCH_BEND.into())),
            Self::Program | Self::Registered(_) | Self::Assignable(_) => None,
        }
    }
}

/// What a channel voice message does to its channel's state: the one
/// classification a record of what a stream said and a clip's chase share.
///
/// Notes, polyphonic pressure and the per-note and relative controllers are not
/// channel state ([`of`](Self::of) answers `None`): a per-note controller ends with its note (M2-104 section
/// 7.4) and a relative one adds to what is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelEffect {
    /// Sets an absolute value of the channel's state.
    Sets(ChannelState),
    /// A mode message (Local Control, Omni Off, Omni On, Mono On, Poly On): a
    /// command, not a value to restore, whose setting a receiver still keeps.
    /// Omni, Mono and Poly also end the channel's notes
    /// ([`ControllerNumber::ends_notes`]).
    Mode(ChannelMode),
    /// All Sound Off (CC 120) or All Notes Off (CC 123): ends the channel's notes
    /// and sets nothing.
    EndsNotes,
    /// Reset All Controllers (CC 121): returns what RP-015 lists to its normal
    /// position.
    ResetsControllers,
}

impl ChannelEffect {
    /// What a channel voice message of either protocol does, or `None` when it is no
    /// channel state (a message of another type is none). A MIDI 1.0 bank select, parameter
    /// select and data entry are controllers here: pairing them is the caller's.
    #[must_use]
    pub fn of(message: &Message) -> Option<Self> {
        match *message {
            Message::Midi1ChannelVoice(_, voice) => Self::of_midi1(voice),
            Message::Midi2ChannelVoice(_, voice) => Self::of_midi2(voice),
            _ => None,
        }
    }

    /// What a MIDI 1.0 channel voice message does, or `None` when it is no
    /// channel state. A bank select, a parameter select and a data entry are
    /// controllers here: pairing them is the caller's.
    fn of_midi1(voice: channel_voice::ChannelVoice) -> Option<Self> {
        match voice {
            channel_voice::ChannelVoice::ControlChange { controller, .. } => {
                Self::of_controller(controller)
            }
            channel_voice::ChannelVoice::ProgramChange(_) => {
                Some(Self::Sets(ChannelState::Program))
            }
            channel_voice::ChannelVoice::ChannelPressure(_) => {
                Some(Self::Sets(ChannelState::Pressure))
            }
            channel_voice::ChannelVoice::PitchBend(_) => Some(Self::Sets(ChannelState::Bend)),
            channel_voice::ChannelVoice::NoteOn { .. }
            | channel_voice::ChannelVoice::NoteOff { .. }
            | channel_voice::ChannelVoice::PolyPressure { .. } => None,
        }
    }

    /// What a MIDI 2.0 channel voice message does, or `None` when it is no
    /// channel state. The controllers a MIDI 2.0 stream ignores
    /// ([`receivers_ignore`]) are none.
    fn of_midi2(voice: midi2::ChannelVoice) -> Option<Self> {
        match voice {
            midi2::ChannelVoice::ControlChange { controller, .. }
                if !receivers_ignore(controller) =>
            {
                Self::of_controller(controller)
            }
            midi2::ChannelVoice::ProgramChange { .. } => Some(Self::Sets(ChannelState::Program)),
            midi2::ChannelVoice::ChannelPressure(_) => Some(Self::Sets(ChannelState::Pressure)),
            midi2::ChannelVoice::PitchBend(_) => Some(Self::Sets(ChannelState::Bend)),
            midi2::ChannelVoice::Registered { controller, .. } => {
                Some(Self::Sets(ChannelState::Registered(controller)))
            }
            midi2::ChannelVoice::Assignable { controller, .. } => {
                Some(Self::Sets(ChannelState::Assignable(controller)))
            }
            _ => None,
        }
    }

    fn of_controller(controller: ControllerNumber) -> Option<Self> {
        Some(match controller {
            ControllerNumber::ALL_SOUND_OFF | ControllerNumber::ALL_NOTES_OFF => Self::EndsNotes,
            ControllerNumber::RESET_ALL => Self::ResetsControllers,
            ControllerNumber::LOCAL_CONTROL => Self::Mode(ChannelMode::LocalControl),
            ControllerNumber::OMNI_MODE_OFF | ControllerNumber::OMNI_MODE_ON => {
                Self::Mode(ChannelMode::Omni)
            }
            ControllerNumber::MONO_MODE_ON | ControllerNumber::POLY_MODE_ON => {
                Self::Mode(ChannelMode::MonoPoly)
            }
            // Events, not values.
            ControllerNumber::PORTAMENTO_CONTROL
            | ControllerNumber::VELOCITY_PREFIX
            | ControllerNumber::DATA_INCREMENT
            | ControllerNumber::DATA_DECREMENT => return None,
            _ => Self::Sets(ChannelState::Controller(controller)),
        })
    }
}
