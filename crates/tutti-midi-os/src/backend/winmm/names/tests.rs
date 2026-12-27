use super::*;

fn names(pairs: &[(&str, &str)]) -> Vec<String> {
    let listed: Vec<PortNames<'_>> = pairs
        .iter()
        .map(|&(name, driver_name)| PortNames { name, driver_name })
        .collect();
    distinct(&listed)
}

#[test]
fn ports_are_named_apart_by_driver_name_then_number_and_a_name_of_their_own_is_kept() {
    let rows: [(&str, &[(&str, &str)], &[&str]); 8] = [
        (
            "a shared friendly name takes the distinct driver names",
            &[
                ("Pad (USB)", "Pad"),
                ("Pad (USB)", "MIDIIN2 (Pad)"),
                ("Pad (USB)", "MIDIIN3 (Pad)"),
            ],
            &["Pad", "MIDIIN2 (Pad)", "MIDIIN3 (Pad)"],
        ),
        (
            "a shared name and driver name are numbered in list order",
            &[("Twin", "Twin"), ("Twin", "Twin"), ("Twin", "Twin")],
            &["Twin", "Twin 2", "Twin 3"],
        ),
        (
            "only the ports that still clash are numbered (X twice clashes, Y is alone)",
            &[("G", "X"), ("G", "X"), ("G", "Y")],
            &["G", "G 2", "Y"],
        ),
        (
            "a name of its own is kept whatever the neighbours are",
            &[("Solo (USB)", "Solo"), ("Twin", "Twin"), ("Twin", "Twin")],
            &["Solo (USB)", "Twin", "Twin 2"],
        ),
        (
            "a lone port keeps its shown name",
            &[("Solo (USB)", "Solo")],
            &["Solo (USB)"],
        ),
        (
            "a unique name is kept after a group that would take it",
            &[("USB MIDI", "USB MIDI"), ("USB MIDI", "X"), ("X", "X")],
            &["USB MIDI", "USB MIDI 2", "X"],
        ),
        (
            "a unique name is kept before a group that would take it",
            &[("X", "X"), ("USB MIDI", "USB MIDI"), ("USB MIDI", "X")],
            &["X", "USB MIDI", "USB MIDI 2"],
        ),
        (
            "a blank driver name is absent and the shown name is numbered",
            &[("Pad", ""), ("Pad", "  "), ("Pad", "\t")],
            &["Pad", "Pad 2", "Pad 3"],
        ),
    ];
    for (case, listed, expected) in rows {
        assert_eq!(names(listed), expected, "{case}");
    }
    assert_eq!(
        names(&[("Pad", ""), ("Pad", "Pad B")]),
        ["Pad", "Pad B"],
        "one blank driver name beside a distinct one"
    );
}

#[test]
fn a_number_never_lands_on_a_name_another_port_has() {
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let all = [("A", "A"), ("A", "A"), ("A 2", "A 2")];
        let listed: Vec<_> = order.iter().map(|&i| all[i]).collect();
        let unique_names = names(&listed);
        let mut sorted = unique_names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 3, "{unique_names:?}");
        let at = order.iter().position(|&i| i == 2).unwrap();
        assert_eq!(
            unique_names[at], "A 2",
            "the unique name is kept: {unique_names:?}"
        );
    }
}

#[test]
fn two_groups_never_take_the_same_driver_name() {
    let all = [("G1", "P"), ("G1", "Q"), ("G2", "P"), ("G2", "R")];
    for turn in 0..all.len() {
        let mut rotated = all;
        rotated.rotate_left(turn);
        let unique_names = names(&rotated);
        let mut sorted = unique_names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), all.len(), "{unique_names:?}");
    }
}
