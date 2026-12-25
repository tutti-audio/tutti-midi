use super::*;

fn instant(micros: u64) -> Instant {
    Instant::from_micros(micros)
}

fn note(n: u32) -> Ump {
    Ump::masked([0x2090_3C00 | n, 0, 0, 0])
}

/// A call that does not fit is refused whole and schedules none of it.
#[test]
fn a_call_past_the_room_is_refused_whole() {
    let outgoing = Outgoing::new(3);
    outgoing.push(instant(10), &[note(1), note(2)]).unwrap();
    assert_eq!(
        outgoing.push(instant(10), &[note(3), note(4)]),
        Err(Refusal::Full)
    );
    assert_eq!(
        outgoing.len(),
        2,
        "nothing of the refused call is scheduled"
    );
    outgoing.push(instant(10), &[note(5)]).unwrap();
    assert_eq!(outgoing.len(), 3);
}

/// A call to send now takes the whole messages that fit and says how many packets that is.
#[test]
fn a_call_to_send_takes_the_prefix_that_fits() {
    let outgoing = Outgoing::new(3);
    assert_eq!(
        outgoing.push_prefix(instant(10), &[note(1), note(2), note(3), note(4)]),
        Ok(3)
    );
    assert_eq!(
        outgoing.push_prefix(instant(10), &[note(5)]),
        Ok(0),
        "no room"
    );
    assert_eq!(outgoing.len(), 3);
}

/// What the thread has taken and not sent is still scheduled, until it says it has sent it.
#[test]
fn what_the_thread_holds_is_still_scheduled() {
    let outgoing = Outgoing::new(4);
    outgoing.push(instant(10), &[note(1), note(2)]).unwrap();
    assert_eq!(outgoing.deadline(), Some(instant(10)));
    assert!(outgoing.take_due(instant(9)).is_none());
    let entry = outgoing.take_due(instant(10)).unwrap();
    assert_eq!(entry.packets.len(), 2);
    assert_eq!(outgoing.len(), 2);
    outgoing.set_current(1);
    assert_eq!(outgoing.len(), 1);
    outgoing.set_current(0);
    assert_eq!(outgoing.len(), 0);
}

/// A closing output takes no packet more, and an output that ended takes none either; both are
/// told so, by a call to send and a call to schedule.
#[test]
fn an_ending_output_takes_no_packet() {
    let outgoing = Outgoing::new(4);
    outgoing.push(instant(10), &[note(1)]).unwrap();
    outgoing.request_close(Closing::AfterSending);
    assert_eq!(outgoing.closing(), Some(Closing::AfterSending));
    assert_eq!(outgoing.push(instant(10), &[note(2)]), Err(Refusal::Ended));
    assert_eq!(
        outgoing.push_prefix(instant(10), &[note(2)]),
        Err(Refusal::Ended)
    );
    assert_eq!(
        outgoing.len(),
        1,
        "what was scheduled before stays to be sent"
    );
}

/// Discarding takes no more and counts what was waiting; a drain does not undo it, and a discard
/// overrides a drain.
#[test]
fn a_discard_overrides_a_drain_and_counts_what_waited() {
    let outgoing = Outgoing::new(4);
    outgoing.push(instant(10), &[note(1), note(2)]).unwrap();
    outgoing.request_close(Closing::AfterSending);
    outgoing.request_close(Closing::Now);
    assert_eq!(outgoing.closing(), Some(Closing::Now));
    outgoing.request_close(Closing::AfterSending);
    assert_eq!(
        outgoing.closing(),
        Some(Closing::Now),
        "a drain does not undo a discard"
    );
    assert_eq!(outgoing.discard(), 2);
    assert_eq!(outgoing.discard(), 0);
    assert_eq!(outgoing.push(instant(10), &[note(3)]), Err(Refusal::Ended));
}

/// The port's release is the first answer given.
#[test]
fn the_release_is_given_once_to_the_one_that_waits() {
    let outgoing = Outgoing::new(1);
    assert!(outgoing.wait_released(Duration::from_millis(1)).is_none());
    outgoing.release(Err(Error::Closed));
    outgoing.release(Ok(()));
    assert!(matches!(
        outgoing.wait_released(Duration::ZERO),
        Some(Err(Error::Closed))
    ));
}

/// The packets counted lost are the sum of the counts, never reset by a read.
#[test]
fn the_packets_lost_add_up() {
    let outgoing = Outgoing::new(1);
    assert_eq!(outgoing.losses(), Losses::ZERO);
    outgoing.lose(Losses::lost(2));
    outgoing.lose(Losses::lost(3));
    assert_eq!(outgoing.losses(), Losses::lost(5));
    assert_eq!(outgoing.losses(), Losses::lost(5));
}
