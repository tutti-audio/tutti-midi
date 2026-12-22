//! The MIDI Tuning Standard in the note logic: the tuning programs, Tuning
//! Program and Bank Select (RPN 3 and 4), Single Note Tuning Change and
//! Scale/Octave Tuning, and what each says to a voice that sounds and one that
//! starts. A key's tuning is its offset from equal temperament in semitones.

use std::num::NonZeroUsize;

use crate::support::{ALL, One, coarse, general_midi, note_on, say, step};
use tutti_midi_set::Set;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::Rpn;
use tutti_midi1::{MidiChannel, U7, U14};
use tutti_test_support::range_contract::{RangeContract, check_range_contract};
use tutti_ump::midi2::{ChannelVoice, ControlValue};
use tutti_ump::{Group, Message};
use tutti_units::{Losses, Seconds};
use tutti_universal_sysex::tuning::{
    FrequencyData, KeyChange, KeyChanges, KeyTable, Name, NonRealTime, Offsets, RealTime,
    ScaleOctave, SingleNoteTuningChangeBank,
};
use tutti_universal_sysex::{Universal, gm, universal};
use tutti_voicing::tuning::{Capacity, Count, NoSuchTuning};
use tutti_voicing::{VoiceAllocator, VoiceCommand, VoiceConfig, VoiceId};

/// Whether a message is the form that moves sounding notes.
#[derive(Clone, Copy)]
enum Timing {
    RealTime,
    NonRealTime,
}

/// The offsets of a Scale/Octave message, in either of its sizes.
#[derive(Clone, Copy)]
enum Octave {
    Cents([U7; 12]),
    Fine([U14; 12]),
}

fn real_time(message: RealTime) -> Universal {
    Universal::RealTime(universal::RealTime::MidiTuningStandard(message))
}

fn non_real_time(message: NonRealTime) -> Universal {
    Universal::NonRealTime(universal::NonRealTime::MidiTuningStandard(message))
}

fn count(n: u8) -> Count {
    Count::new(n).unwrap()
}

fn tell(core: &mut VoiceAllocator, message: Universal) -> Vec<VoiceCommand> {
    say(core, ALL, message)
}

fn on(core: &mut VoiceAllocator, channel: u8, key: u8) -> Vec<VoiceCommand> {
    step(core, channel, note_on(key))
}

fn rpn(core: &mut VoiceAllocator, channel: u8, which: Rpn, value: u8) -> Vec<VoiceCommand> {
    step(
        core,
        channel,
        ChannelVoice::RegisteredController {
            controller: which,
            value: ControlValue::new(u32::from(value) << 25),
        },
    )
}

/// The tuning a note's `Start` carries.
fn start_tune(commands: &[VoiceCommand]) -> f64 {
    commands
        .iter()
        .find_map(|c| match c {
            VoiceCommand::Start { tune, .. } => Some(tune.get()),
            _ => None,
        })
        .expect("a Start")
}

/// What the `Tune` commands say, by voice.
fn tunes(commands: &[VoiceCommand]) -> Vec<(u64, f64)> {
    commands
        .iter()
        .filter_map(|c| match c {
            VoiceCommand::Tune { id, tune } => Some((id_of(*id), tune.get())),
            _ => None,
        })
        .collect()
}

fn id_of(id: VoiceId) -> u64 {
    id.get()
}

/// The frequency data word of a pitch in semitones and steps of 1/16384.
fn word(semitone: u8, steps: u16) -> FrequencyData {
    FrequencyData::from_parts(U7::new(semitone).unwrap(), U14::new(steps).unwrap())
}

fn change(key: u8, frequency: FrequencyData) -> KeyChange {
    KeyChange {
        key: NoteNumber::new(key).unwrap(),
        frequency,
    }
}

fn note_change(timing: Timing, bank: Option<u8>, program: u8, changes: &[KeyChange]) -> Universal {
    let mut all = KeyChanges::new();
    for &c in changes {
        all.push_within_capacity(c).expect("room");
    }
    let program = U7::new(program).unwrap();
    let with_bank = |bank| SingleNoteTuningChangeBank {
        bank: U7::new(bank).unwrap(),
        program,
        changes: all,
    };
    match (timing, bank) {
        (Timing::RealTime, None) => real_time(RealTime::NoteChange {
            program,
            changes: all,
        }),
        (Timing::RealTime, Some(bank)) => {
            real_time(RealTime::SingleNoteTuningChangeWithBank(with_bank(bank)))
        }
        (Timing::NonRealTime, bank) => non_real_time(NonRealTime::SingleNoteTuningChangeWithBank(
            with_bank(bank.expect("a Non-Real Time change names its bank")),
        )),
    }
}

fn octave(timing: Timing, channels: u16, offsets: Octave) -> Universal {
    let channels = Set::<MidiChannel>::masked(channels);
    match offsets {
        Octave::Cents(bytes) => {
            let message = ScaleOctave {
                channels,
                offsets: Offsets(bytes),
            };
            match timing {
                Timing::RealTime => real_time(RealTime::ScaleOctaveTuning1Byte(message)),
                Timing::NonRealTime => non_real_time(NonRealTime::ScaleOctaveTuning1Byte(message)),
            }
        }
        Octave::Fine(words) => {
            let message = ScaleOctave {
                channels,
                offsets: Offsets(words),
            };
            match timing {
                Timing::RealTime => real_time(RealTime::ScaleOctaveTuning2Byte(message)),
                Timing::NonRealTime => non_real_time(NonRealTime::ScaleOctaveTuning2Byte(message)),
            }
        }
    }
}

/// 1-byte offsets: `cents` over C to B, `0x40` being zero.
fn cents(of: &[(usize, i8)]) -> Octave {
    Octave::Cents(octave_bytes(of))
}

fn octave_bytes(of: &[(usize, i8)]) -> [U7; 12] {
    let mut bytes = [U7::new(0x40).unwrap(); 12];
    for &(class, c) in of {
        bytes[class] = U7::new(0x40_u8.saturating_add_signed(c)).unwrap();
    }
    bytes
}

const SAMPLE: VoiceConfig = VoiceConfig::poly(NonZeroUsize::new(8).unwrap());

/// RP-020: the initial tuning of the instrument is equal temperament: every
/// key of every program starts at its own number, so a note is not retuned.
#[test]
fn every_program_starts_in_equal_temperament() {
    let mut core = VoiceAllocator::new(SAMPLE);
    assert_eq!(start_tune(&on(&mut core, 0, 61)), 0.0);
    let table = core
        .tuning(U7::new(0).unwrap(), U7::new(127).unwrap())
        .unwrap();
    assert_eq!(table, &KeyTable::equal_temperament());
}

/// MTS, Single Note Tuning Change (real time, `08 02`, no bank): bank 0 is the
/// one without a bank byte. `3D 00 00` for key 60 is note 61's pitch: a
/// semitone up. "No change" for another key leaves it where it was. A note
/// struck afterwards on the channel (which plays program 0 of bank 0) has it.
#[test]
fn a_single_note_change_retunes_the_next_note_on_the_programs_channels() {
    let mut core = VoiceAllocator::new(SAMPLE);
    let out = tell(
        &mut core,
        note_change(
            Timing::RealTime,
            None,
            0,
            &[
                change(60, word(61, 0)),
                change(62, FrequencyData::NO_CHANGE),
            ],
        ),
    );
    assert!(out.is_empty(), "nothing sounds");
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 1.0);
    assert_eq!(start_tune(&on(&mut core, 3, 62)), 0.0, "no change");
    assert_eq!(start_tune(&on(&mut core, 0, 61)), 0.0, "another key");
}

/// The fraction is a hundredth of a cent's worth of semitone: `45 40 00` is half
/// a semitone (50 cents) above note 69's pitch.
#[test]
fn the_fraction_of_a_word_is_a_fraction_of_a_semitone() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        note_change(Timing::RealTime, None, 0, &[change(69, word(69, 0x2000))]),
    );
    assert_eq!(start_tune(&on(&mut core, 0, 69)), 0.5);
}

/// MTS: a sounding note affected by a real-time tuning message is re-tuned
/// instantly while it continues to sound: a
/// real-time change tells the voice (`Tune`, no new attack, no cut), once, and
/// only the voices of the key and of channels that play the program.
#[test]
fn a_real_time_change_retunes_the_sounding_note_and_only_it() {
    let mut core = VoiceAllocator::new(SAMPLE);
    on(&mut core, 0, 60);
    on(&mut core, 0, 64);
    on(&mut core, 1, 60);
    // Channel 1 plays program 1.
    rpn(&mut core, 1, Rpn::TUNING_PROGRAM_SELECT, 1);
    let out = tell(
        &mut core,
        note_change(
            Timing::RealTime,
            Some(0),
            0,
            &[change(60, word(60, 0x1000))],
        ),
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(tunes(&out), [(1, 0.25)], "voice 1: key 60 on channel 0");
    // Said again, nothing moves.
    assert!(
        tell(
            &mut core,
            note_change(
                Timing::RealTime,
                Some(0),
                0,
                &[change(60, word(60, 0x1000))]
            )
        )
        .is_empty()
    );
}

/// CA-020: the non-real-time form does not update the currently sounding
/// notes: the sounding voice is left, the next Note On has the new tuning.
#[test]
fn a_non_real_time_change_leaves_the_sounding_note() {
    let mut core = VoiceAllocator::new(SAMPLE);
    on(&mut core, 0, 60);
    let out = tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 0, &[change(60, word(62, 0))]),
    );
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 2.0);
}

/// MTS, Changing Tuning Programs: RPN 3 and 4 select the channel's current
/// tuning at once. A sounding note of the channel follows (`Tune`),
/// a note of another channel does not, and a note struck after is by the new
/// program. The basic channel number discriminates between active tunings.
#[test]
fn rpn_3_and_4_select_the_channels_tuning_and_retune_its_sounding_notes() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(8).unwrap())
            .with_tuning_capacity(Capacity::new(count(2), count(4))),
    );
    // Program 2 of bank 1 raises key 60 by a semitone; program 2 of bank 0 by two.
    for (bank, up) in [(0, 62), (1, 61)] {
        tell(
            &mut core,
            note_change(
                Timing::NonRealTime,
                Some(bank),
                2,
                &[change(60, word(up, 0))],
            ),
        );
    }
    on(&mut core, 0, 60);
    on(&mut core, 1, 60);
    let out = rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 2);
    assert_eq!(tunes(&out), [(1, 2.0)]);
    let out = rpn(&mut core, 0, Rpn::TUNING_BANK_SELECT, 1);
    assert_eq!(tunes(&out), [(1, 1.0)], "bank 1 now");
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 1.0);
    assert_eq!(
        start_tune(&on(&mut core, 2, 60)),
        0.0,
        "channel 2 is on program 0"
    );
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(2).unwrap()
    );
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_bank(),
        U7::new(1).unwrap()
    );
}

/// MTS: an instrument ignores a Tuning Program or Bank number it has no Program
/// or Bank for. A core of one bank of
/// 4 programs ignores program 4 and bank 1, and counts each.
#[test]
fn a_program_or_bank_the_core_has_none_of_is_ignored_and_counted() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
            .with_tuning_capacity(Capacity::new(count(1), count(4))),
    );
    on(&mut core, 0, 60);
    assert!(rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 4).is_empty());
    assert!(rpn(&mut core, 0, Rpn::TUNING_BANK_SELECT, 1).is_empty());
    assert_eq!(core.losses(), Losses::refused(2));
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(0).unwrap()
    );
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_bank(),
        U7::new(0).unwrap()
    );
    // The last program there is is taken.
    rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 3);
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(3).unwrap()
    );
    assert_eq!(core.losses(), Losses::refused(2));
}

/// The same refusal for what is stored: a Single Note Tuning Change or a dump
/// for a program past the capacity changes nothing and is counted; a host's own
/// `store_tuning` answers with the error instead.
#[test]
fn a_change_for_a_program_there_is_no_room_for_is_refused_and_counted() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
            .with_tuning_capacity(Capacity::new(count(1), count(4))),
    );
    let refused = |core: &mut VoiceAllocator, bank: Option<u8>, program: u8| {
        let before = core.losses().refused;
        tell(
            core,
            note_change(Timing::RealTime, bank, program, &[change(60, word(70, 0))]),
        );
        core.losses().refused - before
    };
    assert_eq!(refused(&mut core, Some(0), 4), 1);
    assert_eq!(refused(&mut core, Some(1), 0), 1);
    assert_eq!(refused(&mut core, None, 99), 1);
    assert_eq!(refused(&mut core, Some(0), 3), 0, "the last one exists");
    assert_eq!(
        core.store_tuning(
            U7::new(0).unwrap(),
            U7::new(4).unwrap(),
            KeyTable::equal_temperament()
        ),
        Err(NoSuchTuning {
            bank: U7::new(0).unwrap(),
            program: U7::new(4).unwrap()
        })
    );
    assert_eq!(
        core.losses(),
        Losses::refused(3),
        "the host's call is not counted"
    );
    assert!(
        core.store_tuning(
            U7::new(0).unwrap(),
            U7::new(3).unwrap(),
            KeyTable::equal_temperament()
        )
        .is_ok()
    );
}

/// A tuning count is 1 to 128: `new` and `TryFrom` agree.
#[test]
fn a_tuning_count_is_one_to_128() {
    check_range_contract(&RangeContract {
        new: Count::new,
        get: Count::get,
        valid: &[1, 2, 127, 128],
        invalid: &[0, 129, 255],
    });
    assert_eq!(Capacity::DEFAULT, Capacity::new(count(1), count(128)));
}

/// CA-021: Scale/Octave Tuning offsets the tuning from the currently
/// selected preset; the offsets repeat every octave (key 61 and key 73 are both
/// C#), and each message offsets from the original preset, not from the
/// modified tuning: a second message replaces the first.
#[test]
fn scale_octave_offsets_repeat_every_octave_and_replace_the_last_message() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        octave(Timing::NonRealTime, 0b1, cents(&[(1, 30)])),
    );
    assert!((start_tune(&on(&mut core, 0, 61)) - 0.30).abs() < 1e-6);
    assert!((start_tune(&on(&mut core, 0, 73)) - 0.30).abs() < 1e-6);
    assert_eq!(start_tune(&on(&mut core, 0, 62)), 0.0);
    tell(
        &mut core,
        octave(Timing::NonRealTime, 0b1, cents(&[(2, -64)])),
    );
    assert_eq!(start_tune(&on(&mut core, 0, 61)), 0.0, "not accumulated");
    assert!((start_tune(&on(&mut core, 0, 62)) + 0.64).abs() < 1e-6);
}

/// CA-021: a message can update several MIDI channels at once, one bit
/// a channel; the others keep theirs. Real time: notes already sounding are
/// updated, on the named channels only.
#[test]
fn the_channel_mask_picks_the_channels_and_real_time_moves_their_sounding_notes() {
    let mut core = VoiceAllocator::new(SAMPLE);
    on(&mut core, 0, 60);
    on(&mut core, 1, 60);
    on(&mut core, 15, 60);
    // Channels 1 and 16 (bits 0 and 15), 50 cents on C: the 2-byte `60 00`.
    let mut words = [U14::new(0x2000).unwrap(); 12];
    words[0] = U14::new(0x3000).unwrap();
    let out = tell(
        &mut core,
        octave(Timing::RealTime, 0x8001, Octave::Fine(words)),
    );
    assert_eq!(tunes(&out), [(1, 0.5), (3, 0.5)]);
    assert_eq!(
        start_tune(&on(&mut core, 1, 60)),
        0.0,
        "channel 2 is not named"
    );
    assert_eq!(start_tune(&on(&mut core, 15, 60)), 0.5);
}

/// CA-021: the non-real-time form is a setup message: it does not move a
/// sounding note.
#[test]
fn non_real_time_scale_octave_leaves_the_sounding_notes() {
    let mut core = VoiceAllocator::new(SAMPLE);
    on(&mut core, 0, 60);
    let out = tell(
        &mut core,
        octave(Timing::NonRealTime, 0xFFFF, cents(&[(0, 10)])),
    );
    assert!(out.is_empty());
    assert!((start_tune(&on(&mut core, 0, 60)) - 0.10).abs() < 1e-6);
}

/// A key's tuning is its program's and its channel's offset, summed: key 60 up a
/// semitone in the table and 20 cents by the octave offset.
#[test]
fn the_programs_tuning_and_the_channels_octave_offset_add() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 0, &[change(60, word(61, 0))]),
    );
    tell(
        &mut core,
        octave(Timing::NonRealTime, 0b1, cents(&[(0, 20)])),
    );
    assert!((start_tune(&on(&mut core, 0, 60)) - 1.2).abs() < 1e-6);
}

/// `08 01`/`08 04`, the dumps, store all 128 keys, with "no change" words leaving
/// what is stored, and sound at the next Note On, not now.
#[test]
fn a_key_dump_stores_the_table_and_no_change_keeps_a_key() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 5, &[change(50, word(53, 0))]),
    );
    let mut words = [FrequencyData::NO_CHANGE; 128];
    for k in 0..128u8 {
        if k != 50 {
            words[usize::from(k)] = word(k.saturating_sub(1), 0);
        }
    }
    on(&mut core, 0, 70);
    rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 5);
    let out = tell(
        &mut core,
        non_real_time(NonRealTime::KeyBasedTuningDump {
            bank: U7::new(0).unwrap(),
            program: U7::new(5).unwrap(),
            name: Name::new([U7::new(b'a').unwrap(); 16]),
            table: KeyTable::new(words),
        }),
    );
    assert!(out.is_empty(), "a dump is a setup message");
    assert_eq!(start_tune(&on(&mut core, 0, 70)), -1.0);
    assert_eq!(start_tune(&on(&mut core, 0, 50)), 3.0, "no change kept it");
}

/// The Scale/Octave Tuning Dump stores a program as equal temperament with the
/// twelve offsets; a channel that plays it hears them.
#[test]
fn an_octave_dump_stores_equal_temperament_plus_the_offsets() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        non_real_time(NonRealTime::ScaleOctaveTuningDump1Byte {
            bank: U7::new(0).unwrap(),
            program: U7::new(2).unwrap(),
            name: Name::new([U7::new(b'x').unwrap(); 16]),
            offsets: Offsets(octave_bytes(&[(9, -20)])),
        }),
    );
    rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 2);
    // A is class 9: key 69 is 20 cents flat, to the word's resolution.
    assert!((start_tune(&on(&mut core, 0, 69)) + 0.20).abs() < 1e-3);
    assert_eq!(start_tune(&on(&mut core, 0, 70)), 0.0);
}

/// A Bulk Tuning Dump Request is parsed and answered with nothing: an instrument
/// has no output to reply on.
#[test]
fn a_dump_request_does_nothing_here() {
    let mut core = VoiceAllocator::new(SAMPLE);
    on(&mut core, 0, 60);
    let out = tell(
        &mut core,
        non_real_time(NonRealTime::BulkTuningDumpRequestBank {
            bank: U7::new(0).unwrap(),
            program: U7::new(0).unwrap(),
        }),
    );
    assert!(out.is_empty());
    assert_eq!(core.losses(), Losses::ZERO);
}

/// The percussion channel is key-based: its keys are sounds, not pitches, so
/// no tuning of a key reaches it (as the master tuning does not).
#[test]
fn the_percussion_channel_takes_no_key_tuning() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
            .with_percussion(MidiChannel::new(9).unwrap()),
    );
    tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 0, &[change(40, word(45, 0))]),
    );
    tell(
        &mut core,
        octave(Timing::NonRealTime, 0xFFFF, cents(&[(4, 33)])),
    );
    assert_eq!(start_tune(&on(&mut core, 9, 40)), 0.0);
    assert_ne!(start_tune(&on(&mut core, 0, 40)), 0.0);
}

/// The master tuning and a key's tuning are two terms: the master moves the
/// channel's `Retune`, the key's tuning is the voice's, and neither contains the
/// other.
#[test]
fn a_keys_tuning_is_apart_from_the_channels_pitch() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 0, &[change(60, word(61, 0))]),
    );
    let out = tell(&mut core, coarse(0x42));
    assert!(
        out.iter()
            .all(|c| matches!(c, VoiceCommand::Retune { bend, .. } if bend.get() == 2.0))
    );
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 1.0);
}

/// A legato move to another key is at that key's tuning, and a glide leaves the
/// key it leaves at that key's tuning.
#[test]
fn a_retarget_and_a_glide_carry_the_tuning_of_their_keys() {
    let mut core = VoiceAllocator::new(VoiceConfig::legato());
    tell(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            0,
            &[change(60, word(60, 0x1000)), change(64, word(63, 0))],
        ),
    );
    // Portamento on: the glide leaves the key last struck.
    step(
        &mut core,
        0,
        ChannelVoice::ControlChange {
            controller: ControllerNumber::PORTAMENTO_ON_OFF,
            value: ControlValue::new(127 << 25),
        },
    );
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 0.25);
    let out = on(&mut core, 0, 64);
    let Some(VoiceCommand::Retarget { tune, glide, .. }) = out
        .iter()
        .find(|c| matches!(c, VoiceCommand::Retarget { .. }))
    else {
        panic!("{out:?}");
    };
    assert_eq!(tune.get(), -1.0, "key 64 sounds as 63");
    let glide = glide.expect("portamento");
    assert_eq!(glide.from.get(), 60);
    assert_eq!(glide.from_tune.get(), 0.25);
    assert!(glide.time > Seconds::new(0.0));
}

/// MTS stores tuning programs, not channel controls: General MIDI On returns the
/// channels to their initial status, program 0 of bank 0 and no octave offset
/// (RP-020's default), and what the programs hold stays.
#[test]
fn general_midi_on_returns_the_channels_to_program_zero_and_keeps_the_tables() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 3, &[change(60, word(65, 0))]),
    );
    rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 3);
    tell(&mut core, octave(Timing::NonRealTime, 1, cents(&[(0, 5)])));
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 5.05);
    tell(&mut core, general_midi(gm::Mode::SystemOn));
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(0).unwrap()
    );
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 0.0);
    assert_eq!(
        core.tuning(U7::new(0).unwrap(), U7::new(3).unwrap())
            .unwrap()
            .get(NoteNumber::new(60).unwrap()),
        word(65, 0)
    );
}

/// A Relative Registered Controller (M2-104 7.4.8) nudges the program: +1 of the
/// MSB selects program 1.
#[test]
fn a_relative_registered_controller_steps_the_program() {
    let mut core = VoiceAllocator::new(SAMPLE);
    tell(
        &mut core,
        note_change(Timing::NonRealTime, Some(0), 1, &[change(60, word(61, 0))]),
    );
    step(
        &mut core,
        0,
        ChannelVoice::RelativeRegisteredController {
            controller: Rpn::TUNING_PROGRAM_SELECT,
            data: 1 << 25,
        },
    );
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(1).unwrap()
    );
    assert_eq!(start_tune(&on(&mut core, 0, 60)), 1.0);
}

/// The selection is controller state a successor takes over by chase (RPN 3 and
/// 4 as Registered Controllers on the channel), the tables are not.
#[test]
fn the_chase_carries_the_selected_program_and_bank() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
            .with_tuning_capacity(Capacity::new(count(3), count(8))),
    );
    rpn(&mut core, 5, Rpn::TUNING_PROGRAM_SELECT, 6);
    rpn(&mut core, 5, Rpn::TUNING_BANK_SELECT, 2);
    let mut sent = Vec::new();
    core.chase(Group::MIN, |ump| sent.push(ump));
    let mut heir = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
            .with_tuning_capacity(Capacity::new(count(3), count(8))),
    );
    for ump in sent {
        let Message::Midi2ChannelVoice(address, message) = ump.decode().unwrap() else {
            continue;
        };
        heir.step(address.channel, message, &One, |_| None);
    }
    let channel = heir.channel(MidiChannel::new(5).unwrap());
    assert_eq!(
        (channel.tuning_program(), channel.tuning_bank()),
        (U7::new(6).unwrap(), U7::new(2).unwrap())
    );
}

/// Tuning Program Change and Tuning Bank Select carry their number in the top
/// 7 bits of the data; the 25 bits below are undefined and ignored (M2-104
/// section 7.4.7.1).
/// Spec: m2-104/7.4.7.1#3, m2-104/7.4.7.1#4
#[test]
fn rpn_3_and_4_read_only_the_top_seven_bits() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(8).unwrap())
            .with_tuning_capacity(Capacity::new(count(3), count(4))),
    );
    let select = |core: &mut VoiceAllocator, which: Rpn, number: u32, below: u32| {
        step(
            core,
            0,
            ChannelVoice::RegisteredController {
                controller: which,
                value: ControlValue::new(number << 25 | below),
            },
        )
    };
    for below in [0, 1, 0x00FF_FFFF, 0x01FF_FFFF] {
        select(&mut core, Rpn::TUNING_PROGRAM_SELECT, 2, below);
        select(&mut core, Rpn::TUNING_BANK_SELECT, 2, below);
        assert_eq!(
            core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
            U7::new(2).unwrap()
        );
        assert_eq!(
            core.channel(MidiChannel::new(0).unwrap()).tuning_bank(),
            U7::new(2).unwrap()
        );
        select(&mut core, Rpn::TUNING_PROGRAM_SELECT, 0, 0);
        select(&mut core, Rpn::TUNING_BANK_SELECT, 0, 0);
    }
}

/// MTS, Bulk Tuning Dump Reply (`08 01`): the form with no bank stores the table
/// as bank 0's.
#[test]
fn a_bulk_dump_reply_stores_its_table_in_bank_0() {
    let mut core = VoiceAllocator::new(SAMPLE);
    let mut table = KeyTable::equal_temperament();
    table.set(NoteNumber::new(60).unwrap(), word(61, 0));
    tell(
        &mut core,
        non_real_time(NonRealTime::BulkDumpReply {
            program: U7::new(3).unwrap(),
            name: Name::new([U7::new(b'b').unwrap(); 16]),
            table,
        }),
    );
    assert_eq!(core.tuning(U7::MIN, U7::new(3).unwrap()), Some(&table));
}
