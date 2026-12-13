//! What a packet says about the notes it starts and ends: the keys a note names, the packets
//! a queue must not lose, and the packets that close a held note or a sustain pedal.

use crate::{address_index, channel::address_of_lane};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::controller::ControllerNumber;
use tutti_midi1::{U7, channel_voice};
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

/// The held-key fact of a packet, for an observer that must close what a stream opened:
/// a note on or off by its `(group, channel, note)` key, whichever protocol the packet is
/// in, or the sustain pedal (CC 64) of a channel going down or up. A MIDI 1.0 Note On at
/// velocity 0 is an off, a MIDI 2.0 one an on, as in [`Ump::is_note_off`]. It is read from a
/// packet with `NoteKeyEvent::try_from(&ump)`, or from a decoded [`Message`] the same way.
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
#[non_exhaustive]
pub struct NoteKeyEventError {}

impl NoteKeyEventError {
    const fn new() -> Self {
        Self {}
    }
}

impl TryFrom<&Ump> for NoteKeyEvent {
    type Error = NoteKeyEventError;

    /// A packet that is no key event is the common case of an observer reading every
    /// packet of a stream, so it is an error value, never a panic.
    fn try_from(ump: &Ump) -> Result<Self, NoteKeyEventError> {
        ump.decode()
            .map_err(|_| NoteKeyEventError::new())
            .and_then(|message| Self::try_from(&message))
    }
}

impl TryFrom<&Message> for NoteKeyEvent {
    type Error = NoteKeyEventError;

    /// The key event of a decoded message, for a reader that has decoded the packet
    /// already.
    fn try_from(message: &Message) -> Result<Self, NoteKeyEventError> {
        let (protocol, address, fact) = match *message {
            Message::Midi1ChannelVoice(address, voice) => {
                let fact = match voice {
                    channel_voice::ChannelVoice::NoteOn { note, velocity }
                        if velocity == U7::MIN =>
                    {
                        Fact::Off(note)
                    }
                    channel_voice::ChannelVoice::NoteOn { note, .. } => Fact::On(note),
                    channel_voice::ChannelVoice::NoteOff { note, .. } => Fact::Off(note),
                    channel_voice::ChannelVoice::ControlChange { controller, value } => {
                        Fact::Control(controller, value.into())
                    }
                    _ => return Err(NoteKeyEventError::new()),
                };
                (Protocol::Midi1, address, fact)
            }
            Message::Midi2ChannelVoice(address, voice) => {
                let fact = match voice {
                    midi2::ChannelVoice::NoteOn { note, .. } => Fact::On(note),
                    midi2::ChannelVoice::NoteOff { note, .. } => Fact::Off(note),
                    midi2::ChannelVoice::ControlChange { controller, value } => {
                        Fact::Control(controller, value)
                    }
                    _ => return Err(NoteKeyEventError::new()),
                };
                (Protocol::Midi2, address, fact)
            }
            _ => return Err(NoteKeyEventError::new()),
        };
        match fact {
            Fact::On(note) => Ok(Self::On(NoteKey::new(address, note))),
            Fact::Off(note) => Ok(Self::Off(NoteKey::new(address, note))),
            Fact::Control(controller, value) if controller == ControllerNumber::SUSTAIN => {
                Ok(Self::Sustain {
                    protocol,
                    address,
                    down: value.is_on(),
                })
            }
            Fact::Control(..) => Err(NoteKeyEventError::new()),
        }
    }
}

/// What a channel voice message of either protocol says that a held key needs.
enum Fact {
    On(NoteNumber),
    Off(NoteNumber),
    Control(ControllerNumber, ControlValue),
}
