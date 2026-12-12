//! What a packet says about the notes it starts and ends: the keys a note names, the packets
//! a queue must not lose, and the packets that close a held note or a sustain pedal.

use crate::{address_index, address_index::address_of_lane};
use tutti_ump::{Address, ControllerNumber, NoteNumber, Protocol, Ump};

/// Whether this is a channel-mode panic: a Control Change (a MIDI 1.0 or
/// MIDI 2.0 channel-voice packet, types `0x2` and `0x4`) of a controller
/// that ends every sounding note.
///
/// With a note-off ([`Ump::is_note_off`]) these are the
/// packets whose loss leaves a sound hanging: a queue that must drop an
/// event keeps them in preference to any other. The channel-mode
/// controllers that end every sounding note are panics: All Sound Off
/// (120), All Notes Off (123), Omni Off (124), Omni On (125), Mono Mode On
/// (126) and Poly Mode On (127) (M2-121 section 5.1.4). Reset All
/// Controllers (121) and Local Control (122) end no note and are not
/// panics. The MIDI 2.0 Control Change (M2-104, MIDI 2.0 Control Change
/// Message) keeps the index in the same bits of the first word.
#[inline]
#[must_use]
pub const fn is_panic_controller(ump: &Ump) -> bool {
    let w = ump.0[0];
    match w >> 28 {
        0x2 | 0x4 => {
            let status = (w >> 20) & 0xf;
            let controller = ((w >> 8) & 0x7f) as u8;
            status == 0xb
                && (controller == ControllerNumber::ALL_SOUND_OFF.get()
                    || controller >= ControllerNumber::ALL_NOTES_OFF.get())
        }
        _ => false,
    }
}

/// Whether losing this packet can leave a sound hanging: a note-off
/// ([`Ump::is_note_off`]) or a channel-mode panic
/// ([`is_panic_controller`]).
#[inline]
#[must_use]
pub const fn must_arrive(ump: &Ump) -> bool {
    ump.is_note_off() || is_panic_controller(ump)
}

/// The held-key fact of this packet, for an observer that must close what
/// a stream opened: a note on or off by its `(group, channel, note)` key,
/// whichever protocol the packet is in, or the sustain pedal (CC 64) of a channel going down or up.
/// A MIDI 1.0 Note On at velocity 0 is an off, a MIDI 2.0 one an on, as in
/// [`Ump::is_note_off`].
#[inline]
#[must_use]
pub const fn note_key_event(ump: &Ump) -> Option<NoteKeyEvent> {
    let w = ump.0[0];
    let status = (w >> 20) & 0xf;
    let m2 = w >> 28 == 0x4;
    let address = match ump.address() {
        Some(address) => address,
        None => return None,
    };
    let note = NoteNumber::masked((w >> 8) as u8);
    let key = NoteKey::new(address, note);
    match status {
        0x8 => Some(NoteKeyEvent::Off(key)),
        0x9 => {
            if !m2 && w & 0x7f == 0 {
                Some(NoteKeyEvent::Off(key))
            } else {
                Some(NoteKeyEvent::On(key))
            }
        }
        0xb if (w >> 8) & 0x7f == ControllerNumber::SUSTAIN.get() as u32 => {
            let down = if m2 {
                ump.0[1] >= 0x8000_0000
            } else {
                w & 0x7f >= 64
            };
            Some(NoteKeyEvent::Sustain {
                protocol: if m2 { Protocol::Midi2 } else { Protocol::Midi1 },
                address,
                down,
            })
        }
        _ => None,
    }
}

/// The note-off that closes `key`: a MIDI 2.0 Note Off at velocity 0, whatever
/// protocol the note was started in (the key names none).
#[must_use]
pub const fn note_off(key: NoteKey) -> Ump {
    let address = key.address();
    let head = ((address.group.get() as u32) << 24)
        | (0x8 << 20)
        | ((address.channel.get() as u32) << 16)
        | ((key.note().get() as u32) << 8);
    Ump([0x4000_0000 | head, 0, 0, 0])
}

/// Sustain pedal up (CC 64 = 0) on `address`, in `protocol`'s channel
/// voice packet.
#[must_use]
pub const fn sustain_up(protocol: Protocol, address: Address) -> Ump {
    let head = ((address.group.get() as u32) << 24)
        | (0xb << 20)
        | ((address.channel.get() as u32) << 16)
        | ((ControllerNumber::SUSTAIN.get() as u32) << 8);
    match protocol {
        Protocol::Midi2 => Ump([0x4000_0000 | head, 0, 0, 0]),
        Protocol::Midi1 => Ump([0x2000_0000 | head, 0, 0, 0]),
    }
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
}

/// What [`note_key_event`] reads.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The channel-mode controllers that end every sounding note (120, 123 and
    /// the mode switches 124 to 127) of a Control Change, in either protocol,
    /// on any channel and group, are panics; Reset All Controllers (121) and
    /// Local Control (122) and every other controller are not, nor any other
    /// message type, nor any other status with the same data byte.
    /// Spec: m2-121/5.1.4.1#1, m2-121/5.1.4.3#1, m2-121/5.1.4.4#1, m2-121/5.1.4.5#1, m2-121/5.1.4.6#1, m2-121/5.1.4.7#1
    #[test]
    fn panic_controllers_are_recognised() {
        let m1 = |status: u32, cc: u32| Ump([0x2000_0000 | (status << 16) | (cc << 8), 0, 0, 0]);
        assert!(is_panic_controller(&m1(0xb0, 120)));
        assert!(is_panic_controller(&m1(0xb0, 123)));
        assert!(is_panic_controller(&m1(0xbf, 123)));
        for cc in 124..=127 {
            assert!(is_panic_controller(&m1(0xb0, cc)), "CC {cc}");
            assert!(is_panic_controller(&Ump([
                0x40b2_0000 | (cc << 8),
                0,
                0,
                0
            ])));
        }
        assert!(is_panic_controller(&Ump([
            0x2000_0000 | (0xb3 << 16) | (120 << 8) | 5,
            0,
            0,
            0
        ])));
        assert!(is_panic_controller(&Ump([0x40b5_7800, 0, 0, 0])));
        assert!(is_panic_controller(&Ump([0x40bf_7b00, 0, 0, 0])));
        for cc in [0u32, 64, 119, 121, 122] {
            assert!(!is_panic_controller(&m1(0xb0, cc)), "CC {cc}");
        }
        assert!(!is_panic_controller(&m1(0x90, 120)), "a note-on, key 120");
        assert!(!is_panic_controller(&m1(0x80, 123)), "a note-off, key 123");
        assert!(!is_panic_controller(&Ump([0x4090_7800, 0, 0, 0])));
        assert!(!is_panic_controller(&Ump([0x30b0_7800, 0, 0, 0])), "SysEx7");
        assert!(!is_panic_controller(&Ump([0x10b0_7800, 0, 0, 0])), "System");
    }

    /// What must arrive is a note-off or a panic controller, and nothing else:
    /// a note-on and Mod Wheel (CC 1) may be lost.
    #[test]
    fn only_note_offs_and_panics_must_arrive() {
        let m1 =
            |status: u32, d1: u32| Ump([0x2000_0000 | (status << 16) | (d1 << 8) | 64, 0, 0, 0]);
        assert!(must_arrive(&m1(0x80, 60)));
        assert!(must_arrive(&m1(0xb0, 123)));
        assert!(must_arrive(&m1(0xb0, 120)));
        assert!(!must_arrive(&m1(0x90, 60)));
        assert!(!must_arrive(&m1(0xb0, 1)));
    }
}
