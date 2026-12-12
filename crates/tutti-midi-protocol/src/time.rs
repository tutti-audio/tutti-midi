//! Time values the translation writes: the Flex Set Metronome (M2-104 section 7.5.5) of a click
//! on every beat of a meter, and the Song Position Pointer (M1 p.30; M2-104 section 7.6) of a
//! beat.

use core::num::NonZeroU8;
use tutti_ump::flex::{BarAccents, Metronome};
use tutti_ump::{System, U14};
use tutti_units::{Beat, Real};

/// The Set Metronome fields of a metronome that clicks once on each beat of
/// `signature` and accents the bar's first beat: the primary click is a
/// beat, which is `4 * 24 / note value` MIDI clocks, the bar is undivided
/// (Part 1 the beats per bar, Parts 2 and 3 zero) and no subdivision clicks
/// sound (section 7.5.5). `None` for a note value whose beat is not a whole
/// number of clocks (a 64th note is a clock and a half): no Set Metronome has
/// that form. A whole note has one (96 clocks), though its Set Time Signature
/// does not (`WholeNoteDenominatorError`).
///
/// ```
/// use tutti_midi_protocol::flex_metronome;
/// use tutti_music::TimeSignature;
///
/// let six_eight = flex_metronome(TimeSignature::from_numbers(6, 8).unwrap()).unwrap();
/// assert_eq!(six_eight.clocks_per_click, 12);
/// assert_eq!(six_eight.accents.parts(), [6, 0, 0]);
/// assert_eq!(flex_metronome(TimeSignature::from_numbers(4, 64).unwrap()), None);
/// ```
#[must_use]
pub fn flex_metronome(signature: tutti_music::TimeSignature) -> Option<Metronome> {
    let clocks = 4 * System::TIMING_CLOCKS_PER_QUARTER;
    let value = signature.note_value().get();
    if !clocks.is_multiple_of(value) {
        return None;
    }
    Some(Metronome {
        // At most 96, for a whole note.
        clocks_per_click: (clocks / value) as u8,
        // A bar has 1 to 64 beats, never zero.
        accents: BarAccents::Undivided(NonZeroU8::new(signature.beats_per_bar().get() as u8)?),
        subdivision_1: 0,
        subdivision_2: 0,
    })
}

/// MIDI beats in one quarter-note beat: a MIDI beat is a sixteenth note.
const MIDI_BEATS_PER_BEAT: f64 = 4.0;

/// The Song Position Pointer that names `beat`: sixteenths from the start,
/// rounded to the nearest. `None` for a beat the field cannot hold: before the
/// start (however slightly: a position before the start is refused, never
/// rounded up to it), NaN or infinite, or past the 14-bit field (the largest position is
/// 16383 sixteenths, a beat short of 4096).
///
/// ```
/// use tutti_midi_protocol::song_position;
/// use tutti_units::Beat;
///
/// assert_eq!(song_position(Beat::new(2.0)).map(|p| p.get()), Some(8));
/// assert_eq!(song_position(Beat::new(-1.0)), None);
/// assert_eq!(song_position(Beat::new(4096.0)), None);
/// ```
#[must_use]
pub fn song_position(beat: Beat) -> Option<U14> {
    // A beat before the start is refused whole, not rounded up to 0.
    if beat.get() < 0.0 {
        return None;
    }
    let midi_beats = Real::round(beat.get() * MIDI_BEATS_PER_BEAT);
    // NaN and the infinities fail the range test; the cast is of a whole
    // number in the field.
    if !(0.0..=f64::from(U14::MAX.get())).contains(&midi_beats) {
        return None;
    }
    U14::new(midi_beats as u16)
}
