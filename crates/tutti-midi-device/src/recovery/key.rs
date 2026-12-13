//! What a packet says about the notes it starts and ends: the keys a note names, the packets
//! a full queue should keep, and the packets that put a held note, pedal or pitch bend back at rest.

use super::held::returns_control_to_rest;
use super::{address_index, address_of_lane};
use tutti_midi1::channel_voice;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_ump::channel_voice::{ControlValue, NoteVelocity};
use tutti_ump::stream::Protocol;
use tutti_ump::{Address, Message, Ump, midi2};

/// Returns `true` if `ump` is a Control Change that stops every sounding note on its channel.
///
/// These are All Sound Off (controller 120), All Notes Off (123) and the Mode messages that also
/// act as All Notes Off: Omni Off (124), Omni On (125), Mono Mode On (126) and Poly Mode On (127)
/// (MIDI 1.0 Detailed Specification, Channel Mode Messages). Reset All Controllers (121) and
/// Local Control (122) end no note, so they return `false`. MIDI 1.0 and MIDI 2.0 Control Change
/// packets are both recognised ([`ControllerNumber::ends_notes`] decides).
///
/// # Examples
///
/// ```
/// use tutti_midi_device::recovery::ends_notes;
/// use tutti_ump::Ump;
///
/// let all_notes_off = Ump::masked([0x20B0_7B00, 0, 0, 0]); // MIDI 1.0, controller 123
/// let reset_all_controllers = Ump::masked([0x20B0_7900, 0, 0, 0]); // controller 121
/// assert!(ends_notes(&all_notes_off));
/// assert!(!ends_notes(&reset_all_controllers));
/// ```
#[inline]
#[must_use]
pub fn ends_notes(ump: &Ump) -> bool {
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

/// Returns `true` for a packet that, if lost, can leave a note, a pedal or the pitch bend away
/// from rest: a Note Off ([`Ump::is_note_off`]), a message for which [`ends_notes`] is `true`, a
/// Control Change that sets sustain, portamento, sostenuto, soft pedal or Hold 2 below the middle
/// of its range, a Pitch Bend at its centre, or Reset All Controllers (CC 121), which returns them
/// all to rest, in either protocol. The pedals and the bend are
/// the controls [`HeldControllers`](crate::HeldControllers) tracks.
///
/// A queue that is full and has to discard something should keep these and discard other packets
/// first. This only classifies the packet; nothing here delivers it.
///
/// # Examples
///
/// ```
/// use tutti_midi_device::recovery::is_release;
/// use tutti_ump::Ump;
///
/// assert!(is_release(&Ump::masked([0x2080_3c40, 0, 0, 0]))); // MIDI 1.0 Note Off
/// assert!(!is_release(&Ump::masked([0x2090_3c64, 0, 0, 0]))); // MIDI 1.0 Note On
/// assert!(is_release(&Ump::masked([0x20B0_4000, 0, 0, 0]))); // MIDI 1.0 sustain pedal up
/// assert!(!is_release(&Ump::masked([0x20B0_407F, 0, 0, 0]))); // MIDI 1.0 sustain pedal down
/// ```
#[inline]
#[must_use]
pub fn is_release(ump: &Ump) -> bool {
    ump.is_note_off() || ends_notes(ump) || returns_control_to_rest(ump)
}

/// Identifies one note by its Group, Channel and note number, packed into 15 bits.
///
/// A MIDI 1.0 note and a MIDI 2.0 note with the same three values are the same key, because
/// MIDI 2.0 translates between the two field for field (M2-104 Appendix D.3).
///
/// # Examples
///
/// ```
/// use tutti_midi_device::recovery::NoteKey;
/// use tutti_midi1::MidiChannel;
/// use tutti_midi1::channel_voice::NoteNumber;
/// use tutti_ump::{Address, Ump};
///
/// let address = Address::from(MidiChannel::new(0).unwrap());
/// let key = NoteKey::new(address, NoteNumber::new(60).unwrap());
/// assert_eq!(key.note_off(), Ump::masked([0x4080_3c00, 0, 0, 0]));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteKey(u16);

impl NoteKey {
    /// Returns the key of `note` at `address`.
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

    /// Returns the Group and Channel.
    #[must_use]
    pub const fn address(self) -> Address {
        address_of_lane((self.0 >> 7) as u8)
    }

    /// Returns the note number.
    #[must_use]
    pub const fn note(self) -> NoteNumber {
        NoteNumber::masked((self.0 & 0x7f) as u8)
    }

    /// Returns a MIDI 2.0 Note Off, velocity 0, for this note. A key does not record which
    /// protocol started the note, so the result is always MIDI 2.0.
    #[must_use]
    pub fn note_off(self) -> Ump {
        Ump::from(Message::midi2(
            self.address(),
            midi2::ChannelVoice::note_off(self.note(), NoteVelocity::MIN),
        ))
    }
}

/// A change of the sustain pedal (Control Change 64) in a MIDI 1.0 or MIDI 2.0 message.
///
/// Read one with [`Sustain::from_message`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sustain {
    /// The protocol of the packet: [`Protocol::Midi1`] or [`Protocol::Midi2`].
    pub protocol: Protocol,
    /// The Group and Channel.
    pub address: Address,
    /// `true` when the pedal is pressed, that is when its value is in the upper half of the range.
    pub down: bool,
}

impl Sustain {
    /// Returns the pedal change `message` carries, or `None` if it is not a sustain Control
    /// Change. Cheap enough to call on every message of a stream.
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
