//! The MIDI Tuning Standard in the note logic: the tuning programs, Tuning
//! Program and Bank Select (RPN 3 and 4), Single Note Tuning Change and
//! Scale/Octave Tuning, and what each says to a voice that sounds and one that
//! starts. A key's tuning is its offset from equal temperament in semitones.

use std::num::NonZeroUsize;

use crate::support::{ALL, One, apply_universal, coarse_tuning, general_midi, note_on, step};
use tutti_midi_set::Set;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::Rpn;
use tutti_midi1::{MidiChannel, U7, U14};
use tutti_ump::midi2::{ChannelVoice, ControlValue};
use tutti_ump::{Group, Message};
use tutti_units::{Losses, Seconds};
use tutti_universal_sysex::tuning::{
    FrequencyData, KeyChange, KeyChanges, NonRealTime, Offsets, RealTime, ScaleOctave,
    SingleNoteTuningChangeBank,
};
use tutti_universal_sysex::{Universal, gm, universal};
use tutti_voicing::{Capacity, Count, VoiceAllocator, VoiceCommand, VoiceConfig, VoiceId};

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

fn apply_to_all(core: &mut VoiceAllocator, message: Universal) -> Vec<VoiceCommand> {
    apply_universal(core, ALL, message)
}

fn start_note(core: &mut VoiceAllocator, channel: u8, key: u8) -> Vec<VoiceCommand> {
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
fn frequency_data(semitone: u8, steps: u16) -> FrequencyData {
    FrequencyData::from_parts(U7::new(semitone).unwrap(), U14::new(steps).unwrap())
}

fn key_change(key: u8, frequency: FrequencyData) -> KeyChange {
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
fn cents(offsets: &[(usize, i8)]) -> Octave {
    Octave::Cents(octave_bytes(offsets))
}

fn octave_bytes(offsets: &[(usize, i8)]) -> [U7; 12] {
    let mut bytes = [U7::new(0x40).unwrap(); 12];
    for &(class, c) in offsets {
        bytes[class] = U7::new(0x40_u8.saturating_add_signed(c)).unwrap();
    }
    bytes
}

const SAMPLE: VoiceConfig = VoiceConfig::poly(NonZeroUsize::new(8).unwrap());

/// MTS, Single Note Tuning Change (real time, `08 02`, no bank): bank 0 is the
/// one without a bank byte. `3D 00 00` for key 60 is note 61's pitch: a
/// semitone up. "No change" for another key leaves it where it was. A note
/// struck afterwards on the channel (which plays program 0 of bank 0) has it.
#[test]
fn a_single_note_change_retunes_the_next_note_on_the_programs_channels() {
    let mut core = VoiceAllocator::new(SAMPLE);
    let out = apply_to_all(
        &mut core,
        note_change(
            Timing::RealTime,
            None,
            0,
            &[
                key_change(60, frequency_data(61, 0)),
                key_change(62, FrequencyData::NO_CHANGE),
            ],
        ),
    );
    assert!(out.is_empty(), "nothing sounds");
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 1.0);
    assert_eq!(start_tune(&start_note(&mut core, 3, 62)), 0.0, "no change");
    assert_eq!(
        start_tune(&start_note(&mut core, 0, 61)),
        0.0,
        "another key"
    );
}

/// MTS: a sounding note affected by a real-time tuning message is re-tuned
/// instantly while it continues to sound: a
/// real-time change tells the voice (`Tune`, no new attack, no cut), once, and
/// only the voices of the key and of channels that play the program.
#[test]
fn a_real_time_change_retunes_the_sounding_note_and_only_it() {
    let mut core = VoiceAllocator::new(SAMPLE);
    start_note(&mut core, 0, 60);
    start_note(&mut core, 0, 64);
    start_note(&mut core, 1, 60);
    // Channel 1 plays program 1.
    rpn(&mut core, 1, Rpn::TUNING_PROGRAM_SELECT, 1);
    let out = apply_to_all(
        &mut core,
        note_change(
            Timing::RealTime,
            Some(0),
            0,
            &[key_change(60, frequency_data(60, 0x1000))],
        ),
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(tunes(&out), [(1, 0.25)], "voice 1: key 60 on channel 0");
    // Said again, nothing moves.
    assert!(
        apply_to_all(
            &mut core,
            note_change(
                Timing::RealTime,
                Some(0),
                0,
                &[key_change(60, frequency_data(60, 0x1000))]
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
    start_note(&mut core, 0, 60);
    let out = apply_to_all(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            0,
            &[key_change(60, frequency_data(62, 0))],
        ),
    );
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 2.0);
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
        apply_to_all(
            &mut core,
            note_change(
                Timing::NonRealTime,
                Some(bank),
                2,
                &[key_change(60, frequency_data(up, 0))],
            ),
        );
    }
    start_note(&mut core, 0, 60);
    start_note(&mut core, 1, 60);
    let out = rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 2);
    assert_eq!(tunes(&out), [(1, 2.0)]);
    let out = rpn(&mut core, 0, Rpn::TUNING_BANK_SELECT, 1);
    assert_eq!(tunes(&out), [(1, 1.0)], "bank 1 now");
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 1.0);
    assert_eq!(
        start_tune(&start_note(&mut core, 2, 60)),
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
    start_note(&mut core, 0, 60);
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

/// CA-021: a message can update several MIDI channels at once, one bit
/// a channel; the others keep theirs. Real time: notes already sounding are
/// updated, on the named channels only.
#[test]
fn the_channel_mask_picks_the_channels_and_real_time_moves_their_sounding_notes() {
    let mut core = VoiceAllocator::new(SAMPLE);
    start_note(&mut core, 0, 60);
    start_note(&mut core, 1, 60);
    start_note(&mut core, 15, 60);
    // Channels 1 and 16 (bits 0 and 15), 50 cents on C: the 2-byte `60 00`.
    let mut words = [U14::new(0x2000).unwrap(); 12];
    words[0] = U14::new(0x3000).unwrap();
    let out = apply_to_all(
        &mut core,
        octave(Timing::RealTime, 0x8001, Octave::Fine(words)),
    );
    assert_eq!(tunes(&out), [(1, 0.5), (3, 0.5)]);
    assert_eq!(
        start_tune(&start_note(&mut core, 1, 60)),
        0.0,
        "channel 2 is not named"
    );
    assert_eq!(start_tune(&start_note(&mut core, 15, 60)), 0.5);
}

/// CA-021: the non-real-time form is a setup message: it does not move a
/// sounding note.
#[test]
fn non_real_time_scale_octave_leaves_the_sounding_notes() {
    let mut core = VoiceAllocator::new(SAMPLE);
    start_note(&mut core, 0, 60);
    let out = apply_to_all(
        &mut core,
        octave(Timing::NonRealTime, 0xFFFF, cents(&[(0, 10)])),
    );
    assert!(out.is_empty());
    assert!((start_tune(&start_note(&mut core, 0, 60)) - 0.10).abs() < 1e-6);
}

/// CA-020 (MTS p.5): a non-real-time change "will NOT update the currently
/// sounding notes". A later real-time message updates what it names, and leaves
/// a sounding note where it was for everything else: another key of the program,
/// or the channel's Scale/Octave offset.
#[test]
fn a_later_real_time_message_does_not_bring_a_non_real_time_change_to_a_sounding_note() {
    let non_real_time_key_60 = || {
        note_change(
            Timing::NonRealTime,
            Some(0),
            0,
            &[key_change(60, frequency_data(62, 0))],
        )
    };
    let real_time_key_64 = note_change(
        Timing::RealTime,
        Some(0),
        0,
        &[key_change(64, frequency_data(65, 0))],
    );

    let mut core = VoiceAllocator::new(SAMPLE);
    start_note(&mut core, 0, 60);
    start_note(&mut core, 0, 64);
    apply_to_all(&mut core, non_real_time_key_60());
    let out = apply_to_all(&mut core, real_time_key_64);
    assert_eq!(tunes(&out), [(2, 1.0)], "key 64 alone");

    // A real-time Scale/Octave moves the sounding note by its offset alone.
    let mut core = VoiceAllocator::new(SAMPLE);
    start_note(&mut core, 0, 60);
    apply_to_all(&mut core, non_real_time_key_60());
    let out = apply_to_all(
        &mut core,
        octave(Timing::RealTime, 0xFFFF, cents(&[(0, 50)])),
    );
    assert_eq!(tunes(&out).len(), 1);
    assert!((tunes(&out)[0].1 - 0.5).abs() < 1e-6, "{out:?}");
}

/// CA-021: a non-real-time Scale/Octave is a setup message too: a real-time
/// change of a sounding key moves it to the key's new tuning without the offset,
/// which the next Note On has.
#[test]
fn a_real_time_key_change_does_not_bring_a_non_real_time_offset_to_a_sounding_note() {
    let mut core = VoiceAllocator::new(SAMPLE);
    start_note(&mut core, 0, 60);
    apply_to_all(
        &mut core,
        octave(Timing::NonRealTime, 0xFFFF, cents(&[(0, 50)])),
    );
    let out = apply_to_all(
        &mut core,
        note_change(
            Timing::RealTime,
            None,
            0,
            &[key_change(60, frequency_data(62, 0))],
        ),
    );
    assert_eq!(tunes(&out), [(1, 2.0)]);
    let next = start_tune(&start_note(&mut core, 0, 60));
    assert!((next - 2.5).abs() < 1e-6, "{next}");
}

/// A Rhythm Channel is key-based: its keys are sounds, not pitches, so
/// no tuning of a key reaches it (as the master tuning does not).
#[test]
fn a_rhythm_channel_takes_no_key_tuning() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
            .with_rhythm_channels([MidiChannel::new(9).unwrap()].into_iter().collect()),
    );
    apply_to_all(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            0,
            &[key_change(40, frequency_data(45, 0))],
        ),
    );
    apply_to_all(
        &mut core,
        octave(Timing::NonRealTime, 0xFFFF, cents(&[(4, 33)])),
    );
    assert_eq!(start_tune(&start_note(&mut core, 9, 40)), 0.0);
    assert_ne!(start_tune(&start_note(&mut core, 0, 40)), 0.0);
}

/// The master tuning and a key's tuning are two terms: the master moves the
/// channel's `Retune`, the key's tuning is the voice's, and neither contains the
/// other.
#[test]
fn a_keys_tuning_is_apart_from_the_channels_pitch() {
    let mut core = VoiceAllocator::new(SAMPLE);
    apply_to_all(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            0,
            &[key_change(60, frequency_data(61, 0))],
        ),
    );
    let out = apply_to_all(&mut core, coarse_tuning(0x42));
    assert!(
        out.iter()
            .all(|c| matches!(c, VoiceCommand::Retune { bend, .. } if bend.get() == 2.0))
    );
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 1.0);
}

/// A legato move to another key is at that key's tuning, and a glide leaves the
/// key it leaves at that key's tuning.
#[test]
fn a_retarget_and_a_glide_carry_the_tuning_of_their_keys() {
    let mut core = VoiceAllocator::new(VoiceConfig::legato());
    apply_to_all(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            0,
            &[
                key_change(60, frequency_data(60, 0x1000)),
                key_change(64, frequency_data(63, 0)),
            ],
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
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 0.25);
    let out = start_note(&mut core, 0, 64);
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
    apply_to_all(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            3,
            &[key_change(60, frequency_data(65, 0))],
        ),
    );
    rpn(&mut core, 0, Rpn::TUNING_PROGRAM_SELECT, 3);
    apply_to_all(&mut core, octave(Timing::NonRealTime, 1, cents(&[(0, 5)])));
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 5.05);
    apply_to_all(&mut core, general_midi(gm::Mode::SystemOn));
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(0).unwrap()
    );
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 0.0);
    assert_eq!(
        core.tuning(U7::new(0).unwrap(), U7::new(3).unwrap())
            .unwrap()
            .get(NoteNumber::new(60).unwrap()),
        frequency_data(65, 0)
    );
}

/// A Relative Registered Controller (M2-104 7.4.8) nudges the program: +1 of the
/// MSB selects program 1.
#[test]
fn a_relative_registered_controller_steps_the_program() {
    let mut core = VoiceAllocator::new(SAMPLE);
    apply_to_all(
        &mut core,
        note_change(
            Timing::NonRealTime,
            Some(0),
            1,
            &[key_change(60, frequency_data(61, 0))],
        ),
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
    assert_eq!(start_tune(&start_note(&mut core, 0, 60)), 1.0);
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
