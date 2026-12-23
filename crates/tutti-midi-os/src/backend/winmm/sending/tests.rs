use std::time::Duration;

use super::*;

fn instant(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

fn note(n: u32) -> Ump {
    Ump::masked([0x2090_3C00 | n, 0, 0, 0])
}

/// An output with these packets due at 10 microseconds.
fn output(packets: &[Ump]) -> Sending {
    let outgoing = Arc::new(Outgoing::new(16));
    outgoing.push(instant(10), packets).expect("scheduled");
    Sending::new(outgoing)
}

fn drain(sending: &mut Sending, now: Instant) -> Vec<Ump> {
    std::iter::from_fn(|| sending.next_packet(now)).collect()
}

/// A message the driver holds holds back that output's later packets and no other output's: in the
/// turn where the first has handed the driver a System Exclusive message, the second sends all it
/// has due and the first sends nothing; when the driver gives the message back, the first's packets
/// go out, in order, from where it stopped.
#[test]
fn a_message_in_flight_holds_back_only_its_own_outputs_packets() {
    let mut first = output(&[note(1), note(2), note(3)]);
    let mut second = output(&[note(4), note(5)]);
    let now = instant(10);

    // The first writes a packet that hands the driver a System Exclusive message.
    assert_eq!(first.next_packet(now), Some(note(1)));
    first.await_return(web_time::Instant::now() + Duration::from_secs(1));
    assert!(first.return_deadline().is_some());

    // In the same turn the first sends nothing more, and the second sends everything due.
    assert_eq!(first.next_packet(now), None);
    assert_eq!(drain(&mut second, now), [note(4), note(5)]);
    assert_eq!(first.next_packet(now), None, "still waiting");
    assert!(!first.is_idle(), "what waits is still to send");

    // The driver gives the message back: the rest goes out in order.
    first.mark_returned();
    assert!(first.return_deadline().is_none());
    assert_eq!(drain(&mut first, now), [note(2), note(3)]);
    assert!(first.is_idle());
}

/// Nothing is sent before its time, and entries go in the order of their times, those of one time
/// in the order pushed.
#[test]
fn packets_go_by_time_and_entries_of_one_time_in_the_order_pushed() {
    let outgoing = Arc::new(Outgoing::new(16));
    outgoing.push(instant(30), &[note(3)]).unwrap();
    outgoing.push(instant(10), &[note(1)]).unwrap();
    outgoing.push(instant(10), &[note(2)]).unwrap();
    let mut sending = Sending::new(outgoing);
    assert_eq!(sending.next_packet(instant(9)), None);
    assert_eq!(drain(&mut sending, instant(10)), [note(1), note(2)]);
    assert_eq!(sending.next_packet(instant(29)), None);
    assert_eq!(sending.next_packet(instant(30)), Some(note(3)));
}

/// Giving up the entry under way says how many of its packets were not sent, and the outgoing
/// counts what remains of it as gone.
#[test]
fn abandoning_the_entry_counts_what_was_not_sent() {
    let mut sending = output(&[note(1), note(2), note(3)]);
    assert_eq!(sending.next_packet(instant(10)), Some(note(1)));
    assert_eq!(
        sending.outgoing.len(),
        2,
        "what is under way is still scheduled"
    );
    assert_eq!(sending.abandon(), 2);
    assert_eq!(sending.outgoing.len(), 0);
    assert!(sending.is_idle());
}
