//! What a packet says about the notes it starts and ends: the keys a note names, the packets
//! a queue must not lose, and the packets that close a held note or a sustain pedal.

use crate::{address_index, address_index::address_of_lane};
use tutti_ump::{
    Address, ControlValue, ControllerNumber, Message, NoteNumber, NoteVelocity, Protocol, U7, Ump,
    Voice1, Voice2,
};

/// Whether this is a channel-mode panic: a Control Change (a MIDI 1.0 or
/// MIDI 2.0 channel-voice packet) of a controller that ends every sounding
/// note.
///
/// With a note-off ([`Ump::is_note_off`]) these are the packets whose loss leaves a sound
/// hanging: a queue that must drop an event keeps them in preference to any other. The
/// panics are All Sound Off (120), which silences every sounding note (MIDI 1.0 Detailed
/// Specification, Channel Mode Messages, All Sound Off), and the messages the specification
/// says "also function as All Notes Off": All Notes Off (123), Omni Off (124), Omni On
/// (125), Mono Mode On (126) and Poly Mode On (127) (Mode Messages as All Notes Off
/// Messages). Reset All Controllers (121) and Local Control (122) end no note and are not
/// panics.
#[inline]
#[must_use]
pub fn is_panic_controller(ump: &Ump) -> bool {
    let (Ok(Message::Midi1(_, Voice1::ControlChange { controller, .. }))
    | Ok(Message::Midi2(_, Voice2::ControlChange { controller, .. }))) = ump.decode()
    else {
        return false;
    };
    controller == ControllerNumber::ALL_SOUND_OFF
        || controller.get() >= ControllerNumber::ALL_NOTES_OFF.get()
}

/// Whether the value of a switch controller is on: at least half its range (MIDI 1.0
/// Detailed Specification, Control Change messages: 0 to 63 off, 64 to 127 on). A MIDI 1.0 value
/// scales to the MIDI 2.0 one that keeps this rule (M2-115 section 4.1), so one comparison
/// serves both protocols.
pub(crate) fn switch_is_on(value: impl Into<ControlValue>) -> bool {
    value.into() >= ControlValue::CENTER
}

/// Whether losing this packet can leave a sound hanging: a note-off
/// ([`Ump::is_note_off`]) or a channel-mode panic
/// ([`is_panic_controller`]).
#[inline]
#[must_use]
pub fn must_arrive(ump: &Ump) -> bool {
    ump.is_note_off() || is_panic_controller(ump)
}

/// Sustain pedal up (CC 64 = 0) on `address`, in `protocol`'s channel
/// voice packet.
#[must_use]
pub fn sustain_up(protocol: Protocol, address: Address) -> Ump {
    Ump::from(match protocol {
        Protocol::Midi2 => Message::midi2(
            address,
            Voice2::control_change(ControllerNumber::SUSTAIN, ControlValue::MIN),
        ),
        Protocol::Midi1 => Message::midi1(
            address,
            Voice1::control_change(ControllerNumber::SUSTAIN, U7::MIN),
        ),
    })
}

/// A held-note key: group, channel and note, packed in 15 bits. M2-104
/// identifies a note by these three whichever protocol carries it (Appendix
/// D.3 translates the two field for field), so a MIDI 1.0 note and a MIDI 2.0
/// note on one group, channel and note are one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteKey(u16);

impl NoteKey {
    /// The key of `note` on `address`.
    #[must_use]
    pub const fn new(address: Address, note: NoteNumber) -> Self {
        NoteKey(((address_index(address) as u16) << 7) | note.get() as u16)
    }

    /// Packed form, `0..=32767`.
    #[must_use]
    pub const fn index(self) -> u16 {
        self.0
    }

    /// From the packed form; the high bit is masked off.
    #[must_use]
    pub const fn masked(i: u16) -> Self {
        NoteKey(i & 0x7fff)
    }

    /// The Group and Channel.
    #[must_use]
    pub const fn address(self) -> Address {
        address_of_lane((self.0 >> 7) as u8)
    }

    /// The note number.
    #[must_use]
    pub const fn note(self) -> NoteNumber {
        NoteNumber::masked((self.0 & 0x7f) as u8)
    }

    /// The packet that closes the key: a MIDI 2.0 Note Off at velocity 0,
    /// whatever protocol the note was started in (the key names none).
    #[must_use]
    pub fn close(self) -> Ump {
        Ump::from(Message::midi2(
            self.address(),
            Voice2::note_off(self.note(), NoteVelocity::MIN),
        ))
    }
}

/// The held-key fact of a packet, for an observer that must close what a stream opened:
/// a note on or off by its `(group, channel, note)` key, whichever protocol the packet is
/// in, or the sustain pedal (CC 64) of a channel going down or up. A MIDI 1.0 Note On at
/// velocity 0 is an off, a MIDI 2.0 one an on, as in [`Ump::is_note_off`]. It is read from a
/// packet with `NoteKeyEvent::try_from(&ump)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteKeyEvent {
    /// A note starts.
    On(NoteKey),
    /// A note ends.
    Off(NoteKey),
    /// The sustain pedal of a channel changes.
    Sustain {
        /// The protocol of the packet: [`Protocol::Midi1`] or [`Protocol::Midi2`].
        protocol: Protocol,
        /// The Group and Channel.
        address: Address,
        /// Pedal down (value at least half).
        down: bool,
    },
}

/// The packet is no note on, note off or sustain pedal message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[error("the packet is no note on, note off or sustain pedal message")]
pub struct NotNoteKeyEvent;

impl TryFrom<&Ump> for NoteKeyEvent {
    type Error = NotNoteKeyEvent;

    /// A packet that is no key event is the common case of an observer reading every
    /// packet of a stream, so it is an error value, never a panic.
    fn try_from(ump: &Ump) -> Result<Self, NotNoteKeyEvent> {
        let (protocol, address, voice) = match ump.decode() {
            Ok(Message::Midi1(address, voice)) => (Protocol::Midi1, address, Voice::One(voice)),
            Ok(Message::Midi2(address, voice)) => (Protocol::Midi2, address, Voice::Two(voice)),
            _ => return Err(NotNoteKeyEvent),
        };
        let key = |note| NoteKey::new(address, note);
        match voice {
            Voice::One(Voice1::NoteOn { note, velocity }) if velocity == U7::MIN => {
                Ok(Self::Off(key(note)))
            }
            Voice::One(Voice1::NoteOn { note, .. }) | Voice::Two(Voice2::NoteOn { note, .. }) => {
                Ok(Self::On(key(note)))
            }
            Voice::One(Voice1::NoteOff { note, .. }) | Voice::Two(Voice2::NoteOff { note, .. }) => {
                Ok(Self::Off(key(note)))
            }
            Voice::One(Voice1::ControlChange { controller, value })
                if controller == ControllerNumber::SUSTAIN =>
            {
                Ok(Self::Sustain {
                    protocol,
                    address,
                    down: switch_is_on(value),
                })
            }
            Voice::Two(Voice2::ControlChange { controller, value })
                if controller == ControllerNumber::SUSTAIN =>
            {
                Ok(Self::Sustain {
                    protocol,
                    address,
                    down: switch_is_on(value),
                })
            }
            _ => Err(NotNoteKeyEvent),
        }
    }
}

/// A channel voice message of either protocol.
enum Voice {
    One(Voice1),
    Two(Voice2),
}
