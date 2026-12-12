//! Flex Set Metronome of a meter (M2-104 section 7.5.5).

use tutti_midi_protocol::flex_metronome;
use tutti_music::TimeSignature;
use tutti_ump::flex::BarAccents;

/// Section 7.5.5: a click on every beat is `4 * 24 / note value` clocks (a
/// quarter 24, an eighth 12, a half 48, a whole 96); the bar is undivided, its
/// beat count in Part 1 and Parts 2 and 3 zero, so the parts add up to the
/// bar's beats; a 64th note's beat (1.5 clocks) has no integer field.
/// Spec: m2-104/7.5.5#5, m2-104/7.5.5#9
#[test]
fn a_metronome_clicks_each_beat_with_an_undivided_bar() {
    for (beats, value, clocks) in [(4, 4, 24), (6, 8, 12), (3, 2, 48), (1, 1, 96), (5, 16, 6)] {
        let m = flex_metronome(TimeSignature::from_numbers(beats, value).unwrap()).unwrap();
        assert_eq!(u32::from(m.clocks_per_click), clocks, "{beats}/{value}");
        assert_eq!(m.accents.parts(), [beats as u8, 0, 0]);
        assert!(matches!(m.accents, BarAccents::Undivided(_)));
        assert_eq!(u32::from(m.accents.beats()), beats);
        assert_eq!((m.subdivision_1, m.subdivision_2), (0, 0));
    }
    assert_eq!(
        flex_metronome(TimeSignature::from_numbers(4, 64).unwrap()),
        None
    );
}
