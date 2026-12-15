use std::time::Duration;

use super::*;

fn at(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

fn note(n: u32) -> Ump {
    Ump::masked([0x2090_3C00 | n, 0, 0, 0])
}

/// An output with these packets due at 10 microseconds.
fn output(packets: &[Ump]) -> Pacing {
    let outgoing = Arc::new(Outgoing::new(16));
    outgoing.push(at(10), packets).expect("scheduled");
    Pacing::new(outgoing)
}

fn drain(pacing: &mut Pacing, now: Instant) -> Vec<Ump> {
    std::iter::from_fn(|| pacing.next(now)).collect()
}

/// A message the driver holds holds back that output's later packets and no other output's: in the
/// turn where the first has handed the driver a System Exclusive message, the second sends all it
/// has due and the first sends nothing; when the driver gives the message back, the first's packets
/// go out, in order, from where it stopped.
#[test]
fn a_message_in_flight_holds_back_only_its_own_outputs_packets() {
    let mut first = output(&[note(1), note(2), note(3)]);
    let mut second = output(&[note(4), note(5)]);
    let now = at(10);

    // The first writes a packet that hands the driver a System Exclusive message.
    assert_eq!(first.next(now), Some(note(1)));
    first.hold(web_time::Instant::now() + Duration::from_secs(1));
    assert!(first.held_until().is_some());

    // In the same turn the first sends nothing more, and the second sends everything due.
    assert_eq!(first.next(now), None);
    assert_eq!(drain(&mut second, now), [note(4), note(5)]);
    assert_eq!(first.next(now), None, "still held");
    assert!(!first.is_idle(), "what is held back is still to send");

    // The driver gives the message back: the rest goes out in order.
    first.release();
    assert!(first.held_until().is_none());
    assert_eq!(drain(&mut first, now), [note(2), note(3)]);
    assert!(first.is_idle());
}

/// Nothing is sent before its time, and entries go in the order of their times, those of one time
/// in the order pushed.
#[test]
fn packets_go_by_time_and_entries_of_one_time_in_the_order_pushed() {
    let outgoing = Arc::new(Outgoing::new(16));
    outgoing.push(at(30), &[note(3)]).unwrap();
    outgoing.push(at(10), &[note(1)]).unwrap();
    outgoing.push(at(10), &[note(2)]).unwrap();
    let mut pacing = Pacing::new(outgoing);
    assert_eq!(pacing.next(at(9)), None);
    assert_eq!(drain(&mut pacing, at(10)), [note(1), note(2)]);
    assert_eq!(pacing.next(at(29)), None);
    assert_eq!(pacing.next(at(30)), Some(note(3)));
}

/// Giving up the entry under way says how many of its packets were not sent, and the outgoing
/// counts what remains of it as gone.
#[test]
fn abandoning_the_entry_counts_what_was_not_sent() {
    let mut pacing = output(&[note(1), note(2), note(3)]);
    assert_eq!(pacing.next(at(10)), Some(note(1)));
    assert_eq!(
        pacing.outgoing.len(),
        2,
        "what is under way is still scheduled"
    );
    assert_eq!(pacing.abandon(), 2);
    assert_eq!(pacing.outgoing.len(), 0);
    assert!(pacing.is_idle());
}
