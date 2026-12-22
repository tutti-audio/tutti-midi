//! The controllers of one channel, as one value.
//!
//! [`ChannelState`] is what a channel has been told that outlives its notes:
//! the 14-bit controllers (modulation, volume, pan, expression), channel
//! pressure, the pitch wheel with its sensitivity and tuning, the Modulation
//! Depth Range, and the portamento and legato switches with the pending
//! Portamento Control. [`VoiceAllocator`](crate::VoiceAllocator) keeps one for each of a
//! Group's sixteen channels and reads every message into it, so the two
//! instruments (and a future one) share one reading of them; an instrument asks
//! for the value it needs when it renders ([`VoiceAllocator::channel`](crate::VoiceAllocator::channel)).
//! The note logic that follows from them (a glide, a legato move) is the core's
//! and reaches the instrument as [`VoiceCommand`](crate::VoiceCommand)s.
//!
//! A channel's whole state is this value and nothing else of the core's is
//! per-channel controller state, so it can be handed on whole (a SoundFont swap
//! keeps what a performer set, and takes a new font).

use tutti_midi1::channel_voice::NoteNumber;
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::{DataEntry, Rpn, channel_tuning, modulation_depth_range};
use tutti_midi1::{U7, U14, gm2};
use tutti_ump::midi2::{BendValue, ChannelVoice, ControlValue};
use tutti_units::{Bipolar, Cents, Normalized, Pan, RoundFrom, Seconds, Semitones};

const MOD_WHEEL_LSB: ControllerNumber = ControllerNumber::MODULATION_WHEEL.lsb().unwrap();
const PORTAMENTO_TIME_LSB: ControllerNumber = ControllerNumber::PORTAMENTO_TIME.lsb().unwrap();
const VOLUME_LSB: ControllerNumber = ControllerNumber::CHANNEL_VOLUME.lsb().unwrap();
const PAN_LSB: ControllerNumber = ControllerNumber::PAN.lsb().unwrap();
const EXPRESSION_LSB: ControllerNumber = ControllerNumber::EXPRESSION.lsb().unwrap();

/// A 14-bit controller with its most significant 7 bits replaced (CC 0 to 31).
/// The least significant 7 bits go to zero: M1 p.12, a receiver sets its concept of the
/// LSB to zero when an MSB is received.
fn with_msb(msb: U7) -> U14 {
    U14::from_msb_lsb(msb, U7::MIN)
}

/// A 14-bit controller with its least significant 7 bits replaced (CC 32 to 63).
fn with_lsb(current: U14, lsb: U7) -> U14 {
    U14::from_msb_lsb(current.msb(), lsb)
}

/// The reading of a 14-bit controller, `0.0..=1.0`.
fn position(value: U14) -> Normalized {
    Normalized::clamped(f64::from(value.get()) / f64::from(U14::MAX.get()))
}

/// A channel's pitch: the wheel, its sensitivity and the Channel Tuning
/// (RP-022: RPN 1 and 2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bend {
    /// The wheel, `-1..=1`.
    pub(crate) position: Bipolar,
    pub(crate) range: Semitones,
    /// Channel Coarse Tuning (RPN 2), whole semitones.
    pub(crate) coarse: Semitones,
    /// Channel Fine Tuning (RPN 1), under a semitone either way.
    pub(crate) fine: Semitones,
}

impl Bend {
    pub(crate) fn semitones(self) -> Semitones {
        self.range * self.position.get() + self.coarse + self.fine
    }
}

/// What a channel has been told, apart from its notes. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelState {
    modulation: U14,
    volume: U14,
    pan: U14,
    expression: U14,
    /// Channel Pressure.
    pressure: Normalized,
    modulation_range: Cents,
    pub(crate) bend: Bend,
    /// Portamento On/Off (CC 65).
    pub(crate) portamento: bool,
    /// Portamento Time (CC 5 and 37).
    portamento_time: U14,
    /// Legato Footswitch (CC 68).
    pub(crate) legato: bool,
    /// The source key of the next note's glide (CC 84), until a Note On uses it.
    pub(crate) glide_from: Option<NoteNumber>,
    /// The key last struck on the channel: what a glide with Portamento on
    /// starts from.
    pub(crate) last_key: Option<NoteNumber>,
    /// The tuning bank (RPN 4) and program (RPN 3) the channel plays by.
    pub(crate) tuning_bank: U7,
    pub(crate) tuning_program: U7,
}

impl ChannelState {
    /// The defaults a device starts with: General MIDI 2 section 3.3 (modulation
    /// 0, volume 100, pan 64, expression 127, portamento off with time 0, no
    /// pressure) and the Modulation Depth Range of section 3.4.4, with a pitch
    /// wheel that spans `bend_range`.
    #[must_use]
    pub fn new(bend_range: Semitones) -> Self {
        Self {
            modulation: U14::MIN,
            volume: with_msb(gm2::DEFAULT_VOLUME),
            pan: with_msb(gm2::DEFAULT_PAN),
            expression: with_msb(gm2::DEFAULT_EXPRESSION),
            pressure: Normalized::MIN,
            modulation_range: gm2::DEFAULT_MODULATION_RANGE,
            bend: Bend {
                position: Bipolar::NEUTRAL,
                range: bend_range,
                coarse: Semitones::new(0.0),
                fine: Semitones::new(0.0),
            },
            portamento: false,
            portamento_time: U14::MIN,
            legato: false,
            glide_from: None,
            last_key: None,
            tuning_bank: const { U7::new(0).unwrap() },
            tuning_program: const { U7::new(0).unwrap() },
        }
    }

    /// Sets what Control Change `controller` at `value` sets in the value, if
    /// it is one of the 14-bit controllers, Portamento On/Off or Portamento Time. A Note On or the
    /// notes are never its business.
    pub(crate) fn control(&mut self, controller: ControllerNumber, value: U7) {
        match controller {
            ControllerNumber::MODULATION_WHEEL => self.modulation = with_msb(value),
            MOD_WHEEL_LSB => self.modulation = with_lsb(self.modulation, value),
            ControllerNumber::CHANNEL_VOLUME => self.volume = with_msb(value),
            VOLUME_LSB => self.volume = with_lsb(self.volume, value),
            ControllerNumber::PAN => self.pan = with_msb(value),
            PAN_LSB => self.pan = with_lsb(self.pan, value),
            ControllerNumber::EXPRESSION => self.expression = with_msb(value),
            EXPRESSION_LSB => self.expression = with_lsb(self.expression, value),
            ControllerNumber::PORTAMENTO_ON_OFF => self.portamento = value.is_on(),
            ControllerNumber::PORTAMENTO_TIME => self.portamento_time = with_msb(value),
            PORTAMENTO_TIME_LSB => {
                self.portamento_time = with_lsb(self.portamento_time, value);
            }
            _ => {}
        }
    }

    /// Channel Pressure.
    pub(crate) fn set_pressure(&mut self, pressure: Normalized) {
        self.pressure = pressure;
    }

    /// The Modulation Depth Range (RPN 5, CA-026) from its data word.
    pub(crate) fn set_modulation_range(&mut self, data: DataEntry) {
        self.modulation_range = modulation_depth_range::read(data);
    }

    /// Writes what this value keeps that `fresh` does not, as the messages
    /// that set it (the chase of a node swap, [`VoiceAllocator::chase`](crate::VoiceAllocator::chase)):
    /// each 14-bit controller as its MSB then, when nonzero, its LSB (M1
    /// p.12: an MSB zeroes the LSB), Portamento On and the Legato Footswitch
    /// as switches, the pending Portamento Control, Channel Pressure, the
    /// pitch wheel, and RPN 0 to 5 as MIDI 2.0 Registered Controllers
    /// with the data words [`VoiceAllocator::step`](crate::VoiceAllocator::step) reads them
    /// from. A value equal to `fresh`'s is left out, so a channel nobody
    /// touched writes nothing. At most [`ChannelState::CHASE_MESSAGES`].
    ///
    /// Not carried: the key last struck, which a portamento glides from.
    pub(crate) fn chase(&self, fresh: &Self, mut emit: impl FnMut(ChannelVoice)) {
        let cc = |controller: ControllerNumber, value: U7| ChannelVoice::ControlChange {
            controller,
            value: ControlValue::from(value),
        };
        let mut fourteen = |msb: ControllerNumber, now: U14, then: U14| {
            if now == then {
                return;
            }
            emit(cc(msb, now.msb()));
            if let (Some(lsb), low) = (msb.lsb(), now.lsb())
                && low.get() != 0
            {
                emit(cc(lsb, low));
            }
        };
        fourteen(
            ControllerNumber::MODULATION_WHEEL,
            self.modulation,
            fresh.modulation,
        );
        fourteen(ControllerNumber::CHANNEL_VOLUME, self.volume, fresh.volume);
        fourteen(ControllerNumber::PAN, self.pan, fresh.pan);
        fourteen(
            ControllerNumber::EXPRESSION,
            self.expression,
            fresh.expression,
        );
        fourteen(
            ControllerNumber::PORTAMENTO_TIME,
            self.portamento_time,
            fresh.portamento_time,
        );
        let switch = |on: bool| U7::new(if on { 127 } else { 0 }).unwrap();
        if self.portamento != fresh.portamento {
            emit(cc(
                ControllerNumber::PORTAMENTO_ON_OFF,
                switch(self.portamento),
            ));
        }
        if self.legato != fresh.legato {
            emit(cc(ControllerNumber::LEGATO_FOOTSWITCH, switch(self.legato)));
        }
        if let Some(key) = self.glide_from {
            emit(cc(
                ControllerNumber::PORTAMENTO_CONTROL,
                U7::masked(key.get()),
            ));
        }
        if self.pressure != fresh.pressure {
            emit(ChannelVoice::ChannelPressure(ControlValue::round_from(
                self.pressure,
            )));
        }
        if self.bend.position != fresh.bend.position {
            emit(ChannelVoice::PitchBend(BendValue::round_from(
                self.bend.position,
            )));
        }
        for rpn in Self::REGISTERED {
            let (now, then) = (self.registered_data(rpn), fresh.registered_data(rpn));
            if let (Some(data), true) = (now, now != then) {
                emit(ChannelVoice::RegisteredController {
                    controller: rpn,
                    value: ControlValue::from(data),
                });
            }
        }
    }

    /// The Registered Controllers this state keeps: RPN 0, 1, 2, 3, 4 and 5.
    const REGISTERED: [Rpn; 6] = [
        Rpn::PITCH_BEND_SENSITIVITY,
        Rpn::CHANNEL_FINE_TUNING,
        Rpn::CHANNEL_COARSE_TUNING,
        Rpn::TUNING_PROGRAM_SELECT,
        Rpn::TUNING_BANK_SELECT,
        Rpn::MODULATION_DEPTH_RANGE,
    ];

    /// The data [`VoiceAllocator::step`](crate::VoiceAllocator::step) would read `rpn`'s
    /// value from, so that the state is the value a Registered Controller set
    /// (the inverse of what it reads), or `None` for a parameter this state
    /// does not keep. The data carries only the resolution the parameter has:
    /// the bits below it are zero (M2-104 section 7.4.7: they are undefined
    /// and ignored).
    pub(crate) fn registered_data(&self, rpn: Rpn) -> Option<DataEntry> {
        match rpn {
            Rpn::PITCH_BEND_SENSITIVITY => {
                // MSB semitones, LSB cents: `bend_sensitivity`'s inverse.
                let hundredths =
                    libm::round(self.bend.range.get() * 100.0).clamp(0.0, 12_799.0) as u32;
                Some(DataEntry::new(
                    U7::masked((hundredths / 100) as u8),
                    U7::masked((hundredths % 100) as u8),
                ))
            }
            Rpn::CHANNEL_FINE_TUNING => Some(channel_tuning::fine_data(self.bend.fine)),
            Rpn::CHANNEL_COARSE_TUNING => Some(channel_tuning::coarse_data(self.bend.coarse)),
            Rpn::TUNING_PROGRAM_SELECT => Some(DataEntry::new(self.tuning_program, U7::MIN)),
            Rpn::TUNING_BANK_SELECT => Some(DataEntry::new(self.tuning_bank, U7::MIN)),
            Rpn::MODULATION_DEPTH_RANGE => {
                Some(modulation_depth_range::data(self.modulation_range))
            }
            _ => None,
        }
    }

    /// The most messages `ChannelState::chase` writes: ten 14-bit halves, two
    /// switches, a Portamento Control, pressure, the wheel and six registered
    /// controllers.
    pub const CHASE_MESSAGES: usize = 21;

    /// The tuning bank the channel plays by (RPN 4), 0 until set.
    #[must_use]
    pub fn tuning_bank(&self) -> U7 {
        self.tuning_bank
    }

    /// The tuning program the channel plays by (RPN 3), 0 until set.
    #[must_use]
    pub fn tuning_program(&self) -> U7 {
        self.tuning_program
    }

    /// The Modulation Wheel's position, `0.0..=1.0` (CC 1 and 33).
    #[must_use]
    pub fn modulation(&self) -> Normalized {
        position(self.modulation)
    }

    /// What a full Modulation Wheel spans: the Modulation Depth Range (RPN 5),
    /// [`gm2::DEFAULT_MODULATION_RANGE`] until set.
    #[must_use]
    pub fn modulation_range(&self) -> Cents {
        self.modulation_range
    }

    /// The modulation depth now ([`gm2::modulation_depth`]).
    #[must_use]
    pub fn modulation_depth(&self) -> Cents {
        gm2::modulation_depth(self.modulation(), self.modulation_range)
    }

    /// Channel Volume's position, `0.0..=1.0` (CC 7 and 39). The law that
    /// turns it into a gain is the instrument's.
    #[must_use]
    pub fn volume(&self) -> Normalized {
        position(self.volume)
    }

    /// Expression's position, `0.0..=1.0` (CC 11 and 43).
    #[must_use]
    pub fn expression(&self) -> Normalized {
        position(self.expression)
    }

    /// Channel Pressure.
    #[must_use]
    pub fn pressure(&self) -> Normalized {
        self.pressure
    }

    /// The stereo position of CC 10 (and 42) by RP-036 ([`gm2::pan`]).
    #[must_use]
    pub fn pan(&self) -> Pan {
        gm2::pan(self.pan)
    }

    /// Where the channel's pitch stands: the wheel over its sensitivity, and the
    /// Channel Tuning (RP-022).
    #[must_use]
    pub fn pitch(&self) -> Semitones {
        self.bend.semitones()
    }

    /// Whether the Legato Footswitch (CC 68) is down.
    #[must_use]
    pub fn legato(&self) -> bool {
        self.legato
    }

    /// Whether Portamento (CC 65) is on.
    #[must_use]
    pub fn portamento(&self) -> bool {
        self.portamento
    }

    /// How long a glide from key `from` to key `to` takes at the channel's
    /// Portamento Time ([`gm2::glide_time`] of the interval, 100 cents to the key).
    pub(crate) fn glide_time(&self, from: NoteNumber, to: NoteNumber) -> Seconds {
        let interval = Semitones::new(f64::from(from.get().abs_diff(to.get()))).to_cents();
        gm2::glide_time(interval, self.portamento_time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M1 p.12: a receiver sets its concept of the LSB to zero when an MSB is
    /// received. After MSB 100, LSB 64, MSB 100 the 14-bit value is
    /// 100 * 128, not 100 * 128 + 64.
    #[test]
    fn an_msb_sets_the_lsb_to_zero() {
        let mut c = ChannelState::new(Semitones::new(2.0));
        c.control(ControllerNumber::CHANNEL_VOLUME, U7::new(100).unwrap());
        c.control(VOLUME_LSB, U7::new(64).unwrap());
        c.control(ControllerNumber::CHANNEL_VOLUME, U7::new(100).unwrap());
        assert_eq!(c.volume(), position(U14::new(100 * 128).unwrap()));
    }
}
