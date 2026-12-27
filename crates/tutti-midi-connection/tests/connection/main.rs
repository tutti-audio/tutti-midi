//! Connections over a MIDI system that the test plays.
//!
//! A wait is for an event, with a bound that only guards a hang. Where a test looks at the time, a
//! slow machine does not make it fail unless it stops for most of a second.
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

mod input;
mod list;
mod output;
mod ready;
mod system;

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::channel_voice::{self, NoteNumber};
use tutti_midi_connection::tutti_midi_os::tutti_ump::midi1::{MidiChannel, U7};
use tutti_midi_connection::tutti_midi_os::tutti_ump::{Message, Ump, midi2};

/// A bound that only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

#[track_caller]
fn assert_silent<E: std::fmt::Debug>(events: &Receiver<E>) {
    let event = events.recv_timeout(Duration::from_millis(50));
    assert!(event.is_err(), "{event:?}");
}

#[track_caller]
fn wait_until(mut is_done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_done() {
        assert!(start.elapsed() < HANG_GUARD, "it takes too long");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A MIDI 1.0 Note On of `key`, velocity 100, on the first channel of the first Group.
fn midi1_note_on(key: u8) -> Ump {
    let note = NoteNumber::new(key).expect("a note number");
    let velocity = U7::new(100).expect("seven bits");
    let voice = channel_voice::Message::note_on(note, velocity);
    Ump::from(Message::midi1(MidiChannel::MIN, voice))
}

/// A MIDI 1.0 note.
pub(crate) fn note() -> Ump {
    midi1_note_on(60)
}

/// A second MIDI 1.0 note, of another key.
pub(crate) fn other_note() -> Ump {
    midi1_note_on(62)
}

/// A note of MIDI 2.0, which a port of MIDI 1.0 does not take.
pub(crate) fn midi2_note() -> Ump {
    let note = NoteNumber::new(60).expect("a note number");
    let voice = midi2::ChannelVoice::note_on(note, midi2::Velocity::new(0xC000));
    Ump::from(Message::midi2(MidiChannel::MIN, voice))
}
