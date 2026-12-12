//! `measure` is the length `write` produces.

use tutti_ump::{MidiChannel, NoteNumber, U7, Voice1};

use super::{measure, write};
use crate::file::{Lead, Meta, SmfEvent, SmfFormat, SysEx, TextKind, Tick, Track};
use crate::smf::SmfDivision;

fn note_on(key: u8) -> SmfEvent {
    SmfEvent::Channel {
        channel: MidiChannel::new(0).unwrap(),
        message: Voice1::note_on(NoteNumber::new(key).unwrap(), U7::new(64).unwrap()),
    }
}

/// `measure` of one track, and the length `write` gives the same file.
fn lengths(track: Track, leads: Vec<Lead>) -> (u64, usize) {
    let tracks = [track];
    let leads = [leads];
    let division = SmfDivision::per_quarter(480);
    let measured = measure(&tracks, &leads).unwrap();
    let written = write(SmfFormat::SingleTrack, division, &tracks, &leads).len();
    (measured, written)
}

/// SMF 1.0 section 3: a status byte equal to the one before it is left out.
/// The file is the 14-byte `MThd` chunk (section 2.1: `MThd`, length 6, the
/// three words), an 8-byte `MTrk` header, and the body: `00 90 3C 40` (delta,
/// status, key, velocity), `0A 3E 40` (the status elided), and End of Track
/// `00 FF 2F 00`: 4 + 3 + 4 = 11 body bytes, 33 in all.
#[test]
fn running_status_is_measured_as_written() {
    let track = Track::new()
        .push(Tick(0), note_on(60))
        .unwrap()
        .push(Tick(10), note_on(62))
        .unwrap();
    assert_eq!(lengths(track, vec![]), (33, 33));
}

/// SMF 1.0 section 3: a sysex or a meta event cancels running status, so the
/// Note On after each carries its status byte again. The body, in bytes:
/// Note On `00 90 3C 40` (4); sysex `00 F0 03 01 02 F7` (6: delta, `F0`, the
/// length 3 of the data and `F7`, the data and `F7`); Note On with status (4);
/// text meta `00 FF 01 02 'h' 'i'` (6); Note On with status (4), a second Note
/// On with the status elided `00 3E 40` (3); End of Track (4). 31 body bytes,
/// 14 + 8 + 31 = 53 in all.
#[test]
fn running_status_resets_after_sysex_and_meta() {
    let sysex = SmfEvent::SysEx(SysEx::complete(&[1, 2]).unwrap());
    let text = SmfEvent::Meta(Meta::text(TextKind::Text, "hi"));
    let track = Track::new()
        .push(Tick(0), note_on(60))
        .unwrap()
        .push(Tick(0), sysex)
        .unwrap()
        .push(Tick(0), note_on(60))
        .unwrap()
        .push(Tick(0), text)
        .unwrap()
        .push(Tick(0), note_on(60))
        .unwrap()
        .push(Tick(0), note_on(62))
        .unwrap();
    assert_eq!(lengths(track, vec![]), (53, 53));
}

/// An `F7` escape cancels running status too, a divided sysex's first packet
/// carries no `F7`, a lead is a meta event at delta 0, and a delta past 127 is
/// a two-byte quantity. The body: lead Track Name `00 FF 03 02 'a' 'b'` (6);
/// Note On (4); escape `00 F7 03 01 02 03` (6); Note On with status (4); sysex
/// start `00 F0 02 05 06` (5); Note On at delta 200 (`81 48`) with status
/// (5); End of Track at delta 0 (4). 34 body bytes, 56 in all.
#[test]
fn escape_start_lead_and_wide_delta_are_measured_as_written() {
    let escape = SmfEvent::Escape([1, 2, 3].into());
    let start = SmfEvent::SysEx(SysEx::start(&[5, 6]).unwrap());
    let track = Track::new()
        .push(Tick(0), note_on(60))
        .unwrap()
        .push(Tick(0), escape)
        .unwrap()
        .push(Tick(0), note_on(60))
        .unwrap()
        .push(Tick(0), start)
        .unwrap()
        .push(Tick(200), note_on(60))
        .unwrap();
    let lead = Lead::TrackName((*b"ab").into());
    assert_eq!(lengths(track, vec![lead]), (56, 56));
}
