//! What a packet says about the notes it starts and ends: the keys a note names, the packets
//! a queue must not lose, and the packets that close a held note or a sustain pedal.

use super::{address_index, address_of_lane};
use tutti_midi1::channel_voice;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_ump::channel_voice::{ControlValue, NoteVelocity};
use tutti_ump::stream::Protocol;
use tutti_ump::{Address, Message, Ump, midi2};

/// Whether this is a channel-mode panic: a Control Change (a MIDI 1.0 or
/// MIDI 2.0 channel-voice packet) of a controller that ends every sounding
/// note ([`ControllerNumber::ends_notes`]).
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
    match ump.decode() {
        Ok(
            Message::Midi1ChannelVoice(
                _,
                channel_voice::ChannelVoice::ControlChange { controller, .. },
            )
            | Message::Midi2ChannelVoice(_, midi2::ChannelVoice::ControlChange { controller, .. }),
        ) => controller.ends_notes(),
        _ => false,
    }
}

/// Whether losing this packet can leave a sound hanging: a note-off
/// ([`Ump::is_note_off`]) or a channel-mode panic
/// ([`is_panic_controller`]).
#[inline]
#[must_use]
pub fn must_arrive(ump: &Ump) -> bool {
    ump.is_note_off() || is_panic_controller(ump)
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
        Self::in_lane(address_index(address), note)
    }

    /// The key of `note` in table position `lane` ([`address_index()`]): the one place the
    /// 15-bit packing is written.
    pub(crate) const fn in_lane(lane: usize, note: NoteNumber) -> Self {
        NoteKey(((lane as u16) << 7) | note.get() as u16)
    }

    /// The key at packed position `index` (`0..=32767`), or `None` past the last.
    pub(crate) const fn at(index: u16) -> Option<Self> {
        if index < 1 << 15 {
            Some(Self(index))
        } else {
            None
        }
    }

    /// Packed form, `0..=32767`.
    pub(crate) const fn index(self) -> u16 {
        self.0
    }

    /// The table position of the key's Group and Channel ([`address_index()`]).
    pub(crate) const fn lane(self) -> usize {
        (self.0 >> 7) as usize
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

    /// The Note Off of the key: a MIDI 2.0 Note Off at velocity 0, whatever protocol the
    /// note was started in (the key names none).
    #[must_use]
    pub fn note_off(self) -> Ump {
        Ump::from(Message::midi2(
            self.address(),
            midi2::ChannelVoice::note_off(self.note(), NoteVelocity::MIN),
        ))
    }
}

/// The sustain pedal (Controller 64) of a channel going down or up, in either protocol: what a
/// source that is cut off leaves held until the pedal comes up. It is read from a decoded
/// [`Message`] with [`from_message`](Self::from_message).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sustain {
    /// The protocol of the packet: [`Protocol::Midi1`] or [`Protocol::Midi2`].
    pub protocol: Protocol,
    /// The Group and Channel.
    pub address: Address,
    /// Pedal down (value at least half).
    pub down: bool,
}

impl Sustain {
    /// The pedal change of a decoded message, or `None` when it is no Control Change of the
    /// sustain pedal, the common case of an observer reading every packet of a stream.
    #[must_use]
    pub fn from_message(message: &Message) -> Option<Self> {
        let (protocol, address, controller, value) = match *message {
            Message::Midi1ChannelVoice(
                address,
                channel_voice::ChannelVoice::ControlChange { controller, value },
            ) => (
                Protocol::Midi1,
                address,
                controller,
                ControlValue::from(value),
            ),
            Message::Midi2ChannelVoice(
                address,
                midi2::ChannelVoice::ControlChange { controller, value },
            ) => (Protocol::Midi2, address, controller, value),
            _ => return None,
        };
        (controller == ControllerNumber::SUSTAIN).then(|| Self {
            protocol,
            address,
            down: value.is_on(),
        })
    }
}
