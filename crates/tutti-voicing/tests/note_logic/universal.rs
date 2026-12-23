//! The Universal System Exclusive messages the note logic reads: Master Volume
//! and Balance (M1 p.57), Master Fine and Coarse Tuning (CA-025) and General
//! MIDI System On, Level 2 System On and Off (M1 p.52, RP-003, RP-015, GM2
//! section 4).

use std::num::NonZeroUsize;

use crate::support::{
    ALL, OWN, apply_universal, balance, coarse_tuning, general_midi, note_on, step, volume,
};
use tutti_midi_set::Set;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::Rpn;
use tutti_midi1::{MidiChannel, U7, U14};
use tutti_ump::midi2::{Attribute, BendValue, ChannelVoice, ControlValue, Velocity};
use tutti_units::{Amplitude, Normalized, Semitones};
use tutti_universal_sysex::tuning::{
    FrequencyData, KeyChange, KeyChanges, NonRealTime, Offsets, RealTime, ScaleOctave,
    SingleNoteTuningChangeBank,
};
use tutti_universal_sysex::{Universal, general_information, gm, universal};
use tutti_voicing::{Patch, VoiceAllocator, VoiceCommand, VoiceConfig, VoiceSpec};

fn control_change(n: u8, value7: u32) -> ChannelVoice {
    ChannelVoice::ControlChange {
        controller: ControllerNumber::new(n).unwrap(),
        value: ControlValue::new(value7 << 25),
    }
}

/// The pitch of each channel a list of commands retunes.
fn retunes(commands: &[VoiceCommand]) -> Vec<(u8, f64)> {
    commands
        .iter()
        .filter_map(|c| match c {
            VoiceCommand::Retune { channel, bend } => Some((channel.get(), bend.get())),
            _ => None,
        })
        .collect()
}

/// GM2 section 3.6: a Rhythm Channel's own wheel moves it only where the rules
/// turn down the recommendation; the master tuning moves it in neither case
/// (CA-025, GM2 section 4.2).
#[test]
fn a_rhythm_channel_is_not_retuned() {
    let rules = VoiceConfig::poly(NonZeroUsize::new(4).unwrap())
        .with_rhythm_channels([MidiChannel::new(9).unwrap()].into_iter().collect());
    let mut core = VoiceAllocator::new(rules);
    let bend = step(&mut core, 9, ChannelVoice::PitchBend(BendValue::MAX));
    assert!(bend.is_empty(), "{bend:?}");
    let mut core = VoiceAllocator::new(rules.with_recommended_ignores(false));
    apply_universal(&mut core, ALL, coarse_tuning(0x4C));
    let bend = step(&mut core, 9, ChannelVoice::PitchBend(BendValue::MAX));
    assert!((retunes(&bend)[0].1 - 2.0).abs() < 1e-3, "the wheel alone");
}

fn gain(core: &VoiceAllocator) -> (f64, f64) {
    let g = core.master_gain();
    (g.left.get(), g.right.get())
}

/// GM2 section 4.1: the volume is proportional to the square of the value,
/// default 7F/7F, and `00 00` is off (M1 p.57).
#[test]
fn master_volume_is_the_square_of_the_value() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(4).unwrap()));
    assert_eq!(gain(&core), (1.0, 1.0));
    assert!(apply_universal(&mut core, ALL, volume(0x2000)).is_empty());
    let (l, r) = gain(&core);
    let expected = (8192.0_f64 / 16383.0).powi(2);
    assert!((l - expected).abs() < 1e-15 && (r - expected).abs() < 1e-15);
    apply_universal(&mut core, ALL, volume(0));
    assert_eq!(gain(&core), (0.0, 0.0));
}

/// M1 p.57: the volume received on the device's own ID and the one received on the
/// All Call ID are tracked apart and multiply, so each level is kept.
#[test]
fn the_own_and_all_call_volumes_are_kept_apart_and_multiply() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(4).unwrap()));
    apply_universal(&mut core, OWN, volume(0x2000));
    apply_universal(&mut core, ALL, volume(0x2000));
    let quarter = (8192.0_f64 / 16383.0).powi(2);
    assert!((gain(&core).0 - quarter * quarter).abs() < 1e-15);
    // Bringing the all-call back up leaves the own level where it was.
    apply_universal(&mut core, ALL, volume(0x3FFF));
    assert!((gain(&core).0 - quarter).abs() < 1e-15);
}

/// M1 p.57: balance `00 00` is hard left, `7F 7F` hard right, and the centre
/// (`40 00`) leaves both sides alone; the knob attenuates the side it turns
/// away from.
#[test]
fn master_balance_attenuates_the_side_it_turns_from() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(4).unwrap()));
    apply_universal(&mut core, ALL, balance(0x2000));
    assert_eq!(gain(&core), (1.0, 1.0));
    apply_universal(&mut core, ALL, balance(0));
    assert_eq!(gain(&core), (1.0, 0.0));
    apply_universal(&mut core, ALL, balance(0x3FFF));
    assert_eq!(gain(&core), (0.0, 1.0));
    apply_universal(&mut core, ALL, balance(0x1000));
    assert_eq!(gain(&core), (1.0, 0.5));
    // Two knobs, both a quarter of the way left: the right side halves twice.
    apply_universal(&mut core, OWN, balance(0x1000));
    assert_eq!(gain(&core), (1.0, 0.25));
}

fn change_settings(core: &mut VoiceAllocator, bend_range: u32) {
    step(core, 0, control_change(7, 20));
    step(core, 0, control_change(11, 50));
    step(core, 0, control_change(1, 90));
    step(core, 0, control_change(10, 0));
    step(core, 0, control_change(64, 127));
    step(core, 0, ChannelVoice::PitchBend(BendValue::MAX));
    step(
        core,
        0,
        ChannelVoice::RegisteredController {
            controller: Rpn::PITCH_BEND_SENSITIVITY,
            value: ControlValue::new(bend_range << 25),
        },
    );
}

/// GM2 section 4.9.2 and RP-015: General MIDI 1 On mutes every sounding note and
/// returns the device to its initial status, which includes Reset All
/// Controllers (modulation 0, expression 127, the pedals up, the wheel centred)
/// and the General MIDI defaults (RP-003: volume 100, a 2 semitone bend range;
/// GM2 section 3.3: pan centre).
#[test]
fn general_midi_on_mutes_and_returns_every_channel_to_its_defaults() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap()).with_bend_range(Semitones::new(12.0)),
    );
    change_settings(&mut core, 24);
    let started = step(&mut core, 0, note_on(60));
    let Some(VoiceCommand::Start { id, .. }) = started.first().copied() else {
        panic!("{started:?}");
    };
    step(&mut core, 5, note_on(62));
    let on = apply_universal(&mut core, ALL, general_midi(gm::Mode::SystemOn));
    assert_eq!(
        on.iter()
            .filter(|c| matches!(c, VoiceCommand::Cut(_)))
            .count(),
        2,
        "each sounding note is cut"
    );
    assert!(on.contains(&VoiceCommand::Cut(id)));
    // The wheel is centred and every channel is told.
    let r = retunes(&on);
    assert_eq!(r.len(), 16);
    assert!(r.iter().all(|&(_, b)| b == 0.0));
    let c = core.channel(MidiChannel::new(0).unwrap());
    assert_eq!(c.modulation(), Normalized::MIN);
    assert_eq!(c.volume(), Normalized::clamped(100.0 * 128.0 / 16383.0));
    assert_eq!(c.expression(), Normalized::clamped(127.0 * 128.0 / 16383.0));
    assert_eq!(
        c.pan_steps(),
        core.channel(MidiChannel::new(7).unwrap()).pan_steps()
    );
    // The range is General MIDI's, not the 12 the instrument was built with
    // nor the 24 a message set: a full wheel is 2 semitones.
    let bend = step(&mut core, 0, ChannelVoice::PitchBend(BendValue::MAX));
    assert!((retunes(&bend)[0].1 - 2.0).abs() < 1e-3);
    // The pedal is up: a key down and up releases at once.
    step(&mut core, 0, note_on(64));
    let off = step(
        &mut core,
        0,
        ChannelVoice::NoteOff {
            note: NoteNumber::new(64).unwrap(),
            velocity: Velocity::CENTER,
            attribute: Attribute::NoAttributeData,
        },
    );
    assert!(
        off.iter()
            .any(|c| matches!(c, VoiceCommand::Release { .. }))
    );
}

/// GM2 section 4.9.3: General MIDI Off returns a device to its initialized
/// mode: here the bend range the instrument's rules were built with.
#[test]
fn general_midi_off_returns_to_the_instruments_own_status() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap()).with_bend_range(Semitones::new(12.0)),
    );
    change_settings(&mut core, 24);
    apply_universal(&mut core, ALL, general_midi(gm::Mode::SystemOff));
    let bend = step(&mut core, 0, ChannelVoice::PitchBend(BendValue::MAX));
    assert!((retunes(&bend)[0].1 - 12.0).abs() < 1e-3);
}

/// General MIDI's initial status is what the all-call messages return to
/// their defaults; a device's own knob (the own-ID volume, M1 p.57) is not a
/// message and stays.
#[test]
fn general_midi_resets_the_master_but_not_the_own_knob() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(4).unwrap()));
    apply_universal(&mut core, ALL, coarse_tuning(0x4C));
    apply_universal(&mut core, ALL, volume(0));
    apply_universal(&mut core, OWN, volume(0x2000));
    let on = apply_universal(&mut core, ALL, general_midi(gm::Mode::SystemOn));
    assert!(retunes(&on).iter().all(|&(_, b)| b == 0.0), "A440 again");
    let quarter = (8192.0_f64 / 16383.0).powi(2);
    assert!((gain(&core).0 - quarter).abs() < 1e-15);
}

/// [`VoiceAllocator::reset`] is a fresh start: the volume, balance and tuning
/// return to their defaults, the device's own levels with the all-call ones.
#[test]
fn reset_returns_the_own_and_all_call_master_levels_to_their_defaults() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(4).unwrap()));
    for recipient in [OWN, ALL] {
        apply_universal(&mut core, recipient, volume(0x2000));
        apply_universal(&mut core, recipient, balance(0));
    }
    apply_universal(&mut core, ALL, coarse_tuning(0x4C));
    core.reset();
    assert_eq!(gain(&core), (1.0, 1.0));
    let channel = MidiChannel::new(0).unwrap();
    assert_eq!(core.channel_pitch(channel), Semitones::new(0.0));
}

/// Two layers a strike.
struct Layered;
impl Patch for Layered {
    fn voices(&self, _: MidiChannel, _: NoteNumber, _: Velocity, spec: &mut dyn FnMut(VoiceSpec)) {
        for tag in 0..2 {
            spec(VoiceSpec {
                group: None,
                scope: 0,
                tag,
            });
        }
    }
}

/// What the tuning receiver says of a note's key reaches each of its voices: the
/// `tune` of the command that moves it, the pitch a glide leaves, and a
/// [`VoiceCommand::Tune`] when a real-time message moves it where it sounds.
#[test]
fn every_voice_of_a_note_is_told_its_keys_tuning() {
    let mut core = VoiceAllocator::new(VoiceConfig::legato());
    apply_universal(
        &mut core,
        ALL,
        stored_note(0, 60, frequency_data(60, 0x1000)),
    );
    apply_universal(&mut core, ALL, stored_note(0, 64, frequency_data(63, 0)));
    let strike = |core: &mut VoiceAllocator, key| {
        core.step(MidiChannel::MIN, note_on(key), &Layered, |_| {
            Some(Amplitude::UNITY)
        })
        .to_vec()
    };
    step(&mut core, 0, control_change(65, 127));
    strike(&mut core, 60);
    let moved: Vec<(f64, f64)> = strike(&mut core, 64)
        .iter()
        .filter_map(|c| match c {
            VoiceCommand::Retarget { tune, glide, .. } => {
                Some((tune.get(), glide.expect("portamento").from_tune.get()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(moved, [(-1.0, 0.25); 2]);

    let mut changes = KeyChanges::new();
    let key = NoteNumber::new(64).unwrap();
    let frequency = frequency_data(66, 0);
    changes
        .push_within_capacity(KeyChange { key, frequency })
        .expect("room");
    let change = RealTime::NoteChange {
        program: U7::MIN,
        changes,
    };
    let out = apply_universal(
        &mut core,
        ALL,
        Universal::RealTime(universal::RealTime::MidiTuningStandard(change)),
    );
    let told: Vec<(u64, f64)> = out
        .iter()
        .filter_map(|c| match c {
            VoiceCommand::Tune { id, tune } => Some((id.get(), tune.get())),
            _ => None,
        })
        .collect();
    assert_eq!(told, [(1, 2.0), (2, 2.0)]);
}

/// The Device Inquiry's messages are for whoever owns the wire: the note logic
/// takes nothing from them.
#[test]
fn the_identity_messages_change_nothing() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(4).unwrap()));
    step(&mut core, 0, note_on(60));
    let before = (core.channels().to_vec(), gain(&core));
    let identity_request = Universal::NonRealTime(universal::NonRealTime::GeneralInformation(
        general_information::Message::IdentityRequest,
    ));
    assert!(apply_universal(&mut core, ALL, identity_request).is_empty());
    assert_eq!((core.channels().to_vec(), gain(&core)), before);
}

/// GM2 section 4.9.1: General MIDI 2 System On (Universal Non-Real Time `09
/// 03`) returns the device to its initial status, whose bend range is General
/// MIDI's 2 semitones.
#[test]
fn general_midi_2_on_returns_every_channel_to_its_defaults() {
    let mut core = VoiceAllocator::new(
        VoiceConfig::poly(NonZeroUsize::new(4).unwrap()).with_bend_range(Semitones::new(12.0)),
    );
    change_settings(&mut core, 24);
    let started = step(&mut core, 0, note_on(60));
    let Some(VoiceCommand::Start { id, .. }) = started.first().copied() else {
        panic!("{started:?}");
    };
    let on = apply_universal(&mut core, ALL, general_midi(gm::Mode::Level2SystemOn));
    assert!(
        on.contains(&VoiceCommand::Cut(id)),
        "the note is cut: {on:?}"
    );
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).volume(),
        Normalized::clamped(100.0 * 128.0 / 16383.0)
    );
    let bend = step(&mut core, 0, ChannelVoice::PitchBend(BendValue::MAX));
    assert!((retunes(&bend)[0].1 - 2.0).abs() < 1e-3);
}

/// GM2 sections 2.5 and 4.9: System On puts the device in its initial status,
/// where every channel is in Mode 3 (Omni Off, Poly), whatever mode the
/// instrument was built with. System Off returns it to that one (section
/// 4.9.3).
///
/// Spec: gm2/rx/initial-mode, gm2/rx/system-on
#[test]
fn general_midi_on_puts_a_monophonic_instrument_in_mode_3() {
    for rules in [VoiceConfig::mono(), VoiceConfig::legato()] {
        for mode in [gm::Mode::SystemOn, gm::Mode::Level2SystemOn] {
            let mut core = VoiceAllocator::new(rules);
            apply_universal(&mut core, ALL, general_midi(mode));
            step(&mut core, 0, note_on(60));
            let second = step(&mut core, 0, note_on(62));
            assert!(
                matches!(second[..], [VoiceCommand::Start { steal: None, .. }]),
                "{:?} after {mode:?}: {second:?}",
                rules.mode
            );
            apply_universal(&mut core, ALL, general_midi(gm::Mode::SystemOff));
            step(&mut core, 0, note_on(60));
            let second = step(&mut core, 0, note_on(62));
            assert!(
                !matches!(second[..], [VoiceCommand::Start { steal: None, .. }]),
                "{:?}: {second:?}",
                rules.mode
            );
        }
    }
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

/// The frequency data word of a pitch in semitones and steps of 1/16384.
fn frequency_data(semitone: u8, steps: u16) -> FrequencyData {
    FrequencyData::from_parts(U7::new(semitone).unwrap(), U14::new(steps).unwrap())
}

/// A non-real-time Single Note Tuning Change of `key` in `program` of bank 0.
fn stored_note(program: u8, key: u8, frequency: FrequencyData) -> Universal {
    let mut changes = KeyChanges::new();
    let key = NoteNumber::new(key).unwrap();
    changes
        .push_within_capacity(KeyChange { key, frequency })
        .expect("room");
    Universal::NonRealTime(universal::NonRealTime::MidiTuningStandard(
        NonRealTime::SingleNoteTuningChangeWithBank(SingleNoteTuningChangeBank {
            bank: U7::MIN,
            program: U7::new(program).unwrap(),
            changes,
        }),
    ))
}

/// A non-real-time 1-byte Scale/Octave Tuning of `cents` on C for channel 1.
fn stored_offset_on_c(cents: u8) -> Universal {
    let mut offsets = [U7::new(0x40).unwrap(); 12];
    offsets[0] = U7::new(0x40 + cents).unwrap();
    Universal::NonRealTime(universal::NonRealTime::MidiTuningStandard(
        NonRealTime::ScaleOctaveTuning1Byte(ScaleOctave {
            channels: Set::masked(1),
            offsets: Offsets(offsets),
        }),
    ))
}

/// MTS stores tuning programs, not channel controls: General MIDI On returns the
/// channels to their initial status, program 0 of bank 0 and no octave offset
/// (RP-020's default), and what the programs hold stays.
#[test]
fn general_midi_on_returns_the_channels_to_program_zero_and_keeps_the_tables() {
    let mut core = VoiceAllocator::new(VoiceConfig::poly(NonZeroUsize::new(8).unwrap()));
    apply_universal(&mut core, ALL, stored_note(3, 60, frequency_data(65, 0)));
    step(
        &mut core,
        0,
        ChannelVoice::RegisteredController {
            controller: Rpn::TUNING_PROGRAM_SELECT,
            value: ControlValue::new(3 << 25),
        },
    );
    apply_universal(&mut core, ALL, stored_offset_on_c(5));
    assert_eq!(start_tune(&step(&mut core, 0, note_on(60))), 5.05);
    apply_universal(&mut core, ALL, general_midi(gm::Mode::SystemOn));
    assert_eq!(
        core.channel(MidiChannel::new(0).unwrap()).tuning_program(),
        U7::new(0).unwrap()
    );
    assert_eq!(start_tune(&step(&mut core, 0, note_on(60))), 0.0);
    assert_eq!(
        core.tuning(U7::new(0).unwrap(), U7::new(3).unwrap())
            .unwrap()
            .get(NoteNumber::new(60).unwrap()),
        frequency_data(65, 0)
    );
}
