use tutti_ump::{ControllerNumber, MidiChannel, U7};

use super::super::*;
use crate::testing::{channel, profile_table};
use CcFunction as F;
use tutti_midi_ci::*;

fn cc(n: u8) -> SuggestedCc {
    SuggestedCc::of(ControllerNumber::new(n).unwrap())
}

#[test]
fn the_profile_id_is_7e_21_00_01_and_the_level() {
    // M2-113 §2.2.
    assert_eq!(
        DefaultCcLevel::MeetsMinimum.profile().to_bytes(),
        [0x7E, 0x21, 0x00, 0x01, 0x01]
    );
    assert_eq!(
        DefaultCcLevel::Partial.profile().to_bytes(),
        [0x7E, 0x21, 0x00, 0x01, 0x00]
    );
}

fn table_with(address: CiDeviceId, level: DefaultCcLevel, enabled: bool) -> ProfileTable {
    profile_table(address, level.profile(), enabled)
}

/// Spec: m2-113/2.2.1#1
#[test]
fn the_profile_is_per_channel_and_only_an_enabled_one_counts() {
    // M2-113 §2.2.1: the Destination is a channel; §2.3: enabled by Set Profile On.
    let ch = MidiChannel::new(3).unwrap();
    for level in [DefaultCcLevel::Partial, DefaultCcLevel::MeetsMinimum] {
        assert_eq!(
            DefaultCcLevel::enabled_on(&table_with(channel(3), level, true), ch),
            Some(level)
        );
        assert_eq!(
            DefaultCcLevel::enabled_on(
                &table_with(channel(3), level, true),
                MidiChannel::new(4).unwrap()
            ),
            None
        );
        assert_eq!(
            DefaultCcLevel::enabled_on(&table_with(channel(3), level, false), ch),
            None
        );
    }
}

/// Spec: m2-113/2.2.1#1
#[test]
fn a_group_wide_enable_is_not_a_channel_enable() {
    let table = table_with(CiDeviceId::Group, DefaultCcLevel::MeetsMinimum, true);
    assert_eq!(
        DefaultCcLevel::enabled_on(&table, MidiChannel::new(0).unwrap()),
        None
    );
}

#[test]
fn a_number_32_above_a_fine_control_is_its_lsb_with_the_same_function_and_reset() {
    // Appendix A rows 32 to 63: the LSB for Control 0 to 31.
    for n in 0..32 {
        let (msb, lsb) = (cc(n), cc(n + 32));
        assert_eq!(msb.part(), CcPart::Msb, "CC {n}");
        assert_eq!(lsb.part(), CcPart::Lsb, "CC {}", n + 32);
        assert_eq!(
            (msb.function(), msb.reset(), msb.value()),
            (lsb.function(), lsb.reset(), lsb.value()),
            "CC {n} and CC {}",
            n + 32
        );
    }
}

#[test]
fn the_table_has_one_row_per_number_in_order() {
    let rows: Vec<u8> = SuggestedCc::all().map(|r| r.controller().get()).collect();
    assert_eq!(rows, (0..=127).collect::<Vec<u8>>());
}

/// Appendix A, one row per number: function, value, part, Reset All Controllers.
const APPENDIX_A: [(F, CcValue, CcPart, CcReset); 128] = [
    // 0
    (F::BankSelect, CcValue::Range, CcPart::Msb, CcReset::Keep),
    // 1
    (
        F::ModWheel,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 2
    (
        F::Breath,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 3
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 4
    (
        F::Foot,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 5
    (
        F::PortamentoTime,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 6
    (F::DataEntry, CcValue::Range, CcPart::Msb, CcReset::Keep),
    // 7
    (F::Volume, CcValue::Range, CcPart::Msb, CcReset::Keep),
    // 8
    (
        F::Balance,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(64).unwrap()),
    ),
    // 9
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 10
    (F::Pan, CcValue::Range, CcPart::Msb, CcReset::Keep),
    // 11
    (
        F::Expression,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(127).unwrap()),
    ),
    // 12
    (
        F::EffectControl1,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 13
    (
        F::EffectControl2,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 14
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 15
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 16
    (
        F::GeneralPurpose1,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 17
    (
        F::GeneralPurpose2,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 18
    (
        F::GeneralPurpose3,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 19
    (
        F::GeneralPurpose4,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 20
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 21
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 22
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 23
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 24
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 25
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 26
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 27
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 28
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 29
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 30
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 31
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Msb,
        CcReset::DeviceSpecific,
    ),
    // 32
    (F::BankSelect, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 33
    (
        F::ModWheel,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 34
    (
        F::Breath,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 35
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 36
    (
        F::Foot,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 37
    (
        F::PortamentoTime,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 38
    (F::DataEntry, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 39
    (F::Volume, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 40
    (
        F::Balance,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(64).unwrap()),
    ),
    // 41
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 42
    (F::Pan, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 43
    (
        F::Expression,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(127).unwrap()),
    ),
    // 44
    (
        F::EffectControl1,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 45
    (
        F::EffectControl2,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 46
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 47
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 48
    (
        F::GeneralPurpose1,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 49
    (
        F::GeneralPurpose2,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 50
    (
        F::GeneralPurpose3,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 51
    (
        F::GeneralPurpose4,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 52
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 53
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 54
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 55
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 56
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 57
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 58
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 59
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 60
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 61
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 62
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 63
    (
        F::Undefined,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 64
    (
        F::Sustain,
        CcValue::Switch,
        CcPart::Whole,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 65
    (
        F::PortamentoSwitch,
        CcValue::Switch,
        CcPart::Whole,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 66
    (
        F::Sostenuto,
        CcValue::Switch,
        CcPart::Whole,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 67
    (
        F::SoftPedal,
        CcValue::Switch,
        CcPart::Whole,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 68
    (
        F::Legato,
        CcValue::LegatoSwitch,
        CcPart::Whole,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 69
    (
        F::Hold2,
        CcValue::Switch,
        CcPart::Whole,
        CcReset::To(U7::new(0).unwrap()),
    ),
    // 70
    (
        F::SoundVariation,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::Keep,
    ),
    // 71
    (F::Resonance, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 72
    (F::ReleaseTime, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 73
    (F::AttackTime, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 74
    (F::Brightness, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 75
    (F::DecayTime, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 76
    (F::VibratoRate, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 77
    (F::VibratoDepth, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 78
    (F::VibratoDelay, CcValue::Range, CcPart::Lsb, CcReset::Keep),
    // 79
    (
        F::SoundController10,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::Keep,
    ),
    // 80
    (
        F::GeneralPurpose5,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 81
    (
        F::GeneralPurpose6,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 82
    (
        F::GeneralPurpose7,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 83
    (
        F::GeneralPurpose8,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::DeviceSpecific,
    ),
    // 84
    (
        F::PortamentoControl,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::Keep,
    ),
    // 85
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 86
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 87
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 88
    (
        F::VelocityPrefix,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::Keep,
    ),
    // 89
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 90
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 91
    (F::ReverbSend, CcValue::Range, CcPart::Whole, CcReset::Keep),
    // 92
    (
        F::Effects2Depth,
        CcValue::Range,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 93
    (F::ChorusSend, CcValue::Range, CcPart::Whole, CcReset::Keep),
    // 94
    (
        F::Effects4Depth,
        CcValue::Range,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 95
    (
        F::Effects5Depth,
        CcValue::Range,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 96
    (
        F::DataIncrement,
        CcValue::Unused,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 97
    (
        F::DataDecrement,
        CcValue::Unused,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 98
    (
        F::NrpnSelect,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(127).unwrap()),
    ),
    // 99
    (
        F::NrpnSelect,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(127).unwrap()),
    ),
    // 100
    (
        F::RpnSelect,
        CcValue::Range,
        CcPart::Lsb,
        CcReset::To(U7::new(127).unwrap()),
    ),
    // 101
    (
        F::RpnSelect,
        CcValue::Range,
        CcPart::Msb,
        CcReset::To(U7::new(127).unwrap()),
    ),
    // 102
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 103
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 104
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 105
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 106
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 107
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 108
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 109
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 110
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 111
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 112
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 113
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 114
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 115
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 116
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 117
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 118
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 119
    (
        F::Undefined,
        CcValue::Undefined,
        CcPart::Whole,
        CcReset::DeviceSpecific,
    ),
    // 120
    (F::AllSoundOff, CcValue::Zero, CcPart::Whole, CcReset::Keep),
    // 121
    (F::ResetAll, CcValue::Zero, CcPart::Whole, CcReset::Keep),
    // 122
    (
        F::LocalControl,
        CcValue::OnOff127,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 123
    (F::AllNotesOff, CcValue::Zero, CcPart::Whole, CcReset::Keep),
    // 124
    (F::OmniModeOff, CcValue::Zero, CcPart::Whole, CcReset::Keep),
    // 125
    (F::OmniModeOn, CcValue::Zero, CcPart::Whole, CcReset::Keep),
    // 126
    (
        F::MonoModeOn,
        CcValue::ChannelCount,
        CcPart::Whole,
        CcReset::Keep,
    ),
    // 127
    (F::PolyModeOn, CcValue::Zero, CcPart::Whole, CcReset::Keep),
];

#[test]
fn every_row_is_the_one_appendix_a_gives() {
    // Swapping any two rows of the table fails here.
    for (n, (function, value, part, reset)) in APPENDIX_A.into_iter().enumerate() {
        let row = cc(u8::try_from(n).unwrap());
        assert_eq!(row.controller().get() as usize, n);
        assert_eq!(
            (row.function(), row.value(), row.part(), row.reset()),
            (function, value, part, reset),
            "CC {n}"
        );
    }
}

#[test]
fn a_function_has_the_name_cc_number_gives_its_number() {
    // One name per concept: a number `ControllerNumber` names has the function of the same name.
    for (number, function) in [
        (ControllerNumber::BANK_SELECT, F::BankSelect),
        (ControllerNumber::MOD_WHEEL, F::ModWheel),
        (ControllerNumber::BREATH, F::Breath),
        (ControllerNumber::FOOT, F::Foot),
        (ControllerNumber::PORTAMENTO_TIME, F::PortamentoTime),
        (ControllerNumber::DATA_ENTRY, F::DataEntry),
        (ControllerNumber::VOLUME, F::Volume),
        (ControllerNumber::BALANCE, F::Balance),
        (ControllerNumber::PAN, F::Pan),
        (ControllerNumber::EXPRESSION, F::Expression),
        (ControllerNumber::BANK_SELECT_LSB, F::BankSelect),
        (ControllerNumber::DATA_ENTRY_LSB, F::DataEntry),
        (ControllerNumber::RESONANCE, F::Resonance),
        (ControllerNumber::RELEASE_TIME, F::ReleaseTime),
        (ControllerNumber::ATTACK_TIME, F::AttackTime),
        (ControllerNumber::BRIGHTNESS, F::Brightness),
        (ControllerNumber::SUSTAIN, F::Sustain),
        (ControllerNumber::PORTAMENTO_SWITCH, F::PortamentoSwitch),
        (ControllerNumber::SOSTENUTO, F::Sostenuto),
        (ControllerNumber::SOFT_PEDAL, F::SoftPedal),
        (ControllerNumber::LEGATO, F::Legato),
        (ControllerNumber::PORTAMENTO_CONTROL, F::PortamentoControl),
        (ControllerNumber::VELOCITY_PREFIX, F::VelocityPrefix),
        (ControllerNumber::ALL_SOUND_OFF, F::AllSoundOff),
        (ControllerNumber::RESET_ALL, F::ResetAll),
        (ControllerNumber::ALL_NOTES_OFF, F::AllNotesOff),
        (ControllerNumber::REVERB_SEND, F::ReverbSend),
        (ControllerNumber::CHORUS_SEND, F::ChorusSend),
        (ControllerNumber::NRPN_LSB, F::NrpnSelect),
        (ControllerNumber::NRPN_MSB, F::NrpnSelect),
        (ControllerNumber::RPN_LSB, F::RpnSelect),
        (ControllerNumber::RPN_MSB, F::RpnSelect),
    ] {
        assert_eq!(SuggestedCc::of(number).function(), function, "{number:?}");
    }
}

#[test]
fn the_part_of_a_fine_control_follows_cc_number_lsb() {
    for n in 0..32 {
        let msb = ControllerNumber::new(n).unwrap();
        let lsb = msb.lsb().unwrap();
        assert_eq!(SuggestedCc::of(msb).part(), CcPart::Msb);
        assert_eq!(SuggestedCc::of(lsb).part(), CcPart::Lsb);
    }
}
