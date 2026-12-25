use super::rig::*;
use super::*;

/// Scheduled packets reach the endpoint at their time and not before, in the order of their times.
/// The test passes constructed instants: no clock is read.
#[test]
fn scheduled_packets_reach_the_endpoint_at_their_time_and_not_before() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED);
    let peer = Some("127.0.0.1:9".parse().unwrap());
    locked
        .scheduled
        .push(instant(300), peer, &[note(3)])
        .unwrap();
    locked
        .scheduled
        .push(instant(100), None, &[note(1), note(2)])
        .unwrap();
    assert_eq!(locked.deadline(), Some(instant(100)));

    locked.handle_due(instant(99));
    assert!(locked.endpoint.sent.is_empty(), "before the first time");
    assert_eq!(locked.scheduled.len(), 3);

    locked.handle_due(instant(100));
    assert_eq!(
        locked.endpoint.sent,
        [(instant(100), None, vec![note(1), note(2)])]
    );
    assert_eq!(locked.deadline(), Some(instant(300)));

    locked.handle_due(instant(299));
    assert_eq!(locked.endpoint.sent.len(), 1, "before the second time");

    // A turn that comes late sends what fell due, the endpoint told the turn's time.
    locked.handle_due(instant(1_000));
    assert_eq!(
        locked.endpoint.sent[1],
        (instant(1_000), peer, vec![note(3)])
    );
    assert_eq!(locked.scheduled.len(), 0);
    assert_eq!(locked.deadline(), None);
    assert_eq!(locked.unsent, Losses::ZERO);
}

/// A time already past is sent at the next turn.
#[test]
fn scheduled_packets_of_a_past_time_are_sent_at_the_next_turn() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED);
    locked.scheduled.push(instant(5), None, &[note(1)]).unwrap();
    locked.handle_due(instant(1_000_000));
    assert_eq!(locked.endpoint.sent.len(), 1);
}

/// The next turn is due at the earlier of the endpoint's deadline and the scheduled packets' time.
#[test]
fn the_thread_is_due_at_the_earlier_of_the_deadline_and_the_scheduled_time() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED);
    assert_eq!(locked.deadline(), None);
    locked.endpoint.due = Some(instant(50));
    assert_eq!(locked.deadline(), Some(instant(50)));
    locked
        .scheduled
        .push(instant(70), None, &[note(1)])
        .unwrap();
    assert_eq!(locked.deadline(), Some(instant(50)));
    locked
        .scheduled
        .push(instant(20), None, &[note(2)])
        .unwrap();
    assert_eq!(locked.deadline(), Some(instant(20)));
}

/// Scheduled packets the endpoint refuses when their time comes are dropped and counted as unsent.
#[test]
fn scheduled_packets_the_endpoint_refuses_are_counted_unsent() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED);
    locked.endpoint.refuses = true;
    locked
        .scheduled
        .push(instant(1), None, &[note(1), note(2)])
        .unwrap();
    locked.scheduled.push(instant(2), None, &[note(3)]).unwrap();
    locked.handle_due(instant(10));
    assert_eq!(locked.unsent, Losses::lost(3));
    assert!(locked.endpoint.sent.is_empty());
    assert_eq!(
        locked.scheduled.len(),
        0,
        "a refused send is not scheduled again"
    );
}

/// `handle_due` reports a timer that was due, and only that.
#[test]
fn a_turn_reports_whether_a_timer_fell_due() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED);
    assert!(!locked.handle_due(instant(10)), "no timer");
    locked.endpoint.due = Some(instant(50));
    assert!(!locked.handle_due(instant(49)));
    assert!(locked.handle_due(instant(50)));
}

/// Packets still scheduled when the thread ends are never sent: they are counted in `unsent` and
/// no longer scheduled.
#[test]
fn scheduled_packets_left_when_the_thread_ends_are_counted_unsent() {
    let mut locked = Locked::new(Probe::new(), SCHEDULED);
    locked
        .scheduled
        .push(instant(100), None, &[note(1), note(2)])
        .unwrap();
    locked
        .scheduled
        .push(instant(200), None, &[note(3)])
        .unwrap();
    locked.unsent = Losses::lost(1);
    locked.discard_scheduled();
    assert_eq!(locked.unsent, Losses::lost(4));
    assert_eq!(locked.scheduled.len(), 0);
    assert_eq!(locked.deadline(), None);
}

/// `send_at` of a time already past sends at the thread's next turn: the UDP packet the endpoint
/// queues for it arrives, and nothing is left pending.
#[test]
fn send_at_a_time_already_past_sends_now() {
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    receiver.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let mut endpoint = Probe::new();
    endpoint.destination = receiver.local_addr().unwrap();
    let rig = Rig::new(endpoint, A_MINUTE);
    let note = note_on(60);
    rig.link
        .schedule_send(tutti_ump::Instant::from_micros(0), None, &[note])
        .unwrap();
    let mut buffer = [0; 16];
    let len = receiver.recv(&mut buffer).expect("the packet is sent");
    assert_eq!(len, 4);
    assert_eq!(rig.link.scheduled(), 0);
    let sent = rig
        .link
        .with_endpoint(|probe, _| probe.sent.clone())
        .unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].2, [note]);
}

/// A `send_at` set while the thread waits a minute for a UDP packet wakes it: the packets go out
/// at their time and not at the end of the minute.
#[test]
fn send_at_a_near_time_wakes_a_thread_in_a_long_wait() {
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    receiver.set_read_timeout(Some(HANG_GUARD)).unwrap();
    let mut endpoint = Probe::new();
    endpoint.destination = receiver.local_addr().unwrap();
    endpoint.echoes = true;
    let rig = Rig::new(endpoint, A_MINUTE);
    // The echo of a first UDP packet is seen before `send_at`, so the thread is back in its read.
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    rig.wait_for(session_reset_peer);
    let note = note_on(60);
    rig.link
        .schedule_send(rig.link.now() + Duration::from_millis(20), None, &[note])
        .unwrap();
    let mut buffer = [0; 16];
    receiver.recv(&mut buffer).expect("the packet is sent");
    assert_eq!(rig.link.scheduled(), 0);
}

/// `send_at` past what the link may keep is refused by name, with every packet of the call
/// returned and none scheduled.
#[test]
fn send_at_past_the_bound_is_refused_and_returns_the_packets() {
    let link = super::unstarted_link();
    let note = |n: u32| note_on(u8::try_from(n).unwrap());
    let later = link.now() + Duration::from_secs(3600);
    let fits: Vec<Ump> = (0..u32::try_from(SCHEDULED).unwrap()).map(note).collect();
    link.schedule_send(later, None, &fits).unwrap();
    assert_eq!(link.scheduled(), SCHEDULED);
    let refused = link.schedule_send(later, None, &[note(100), note(101)]);
    match refused {
        Err(TrySendError::Full(returned)) => assert_eq!(returned, [note(100), note(101)]),
        other => panic!("not refused by name: {other:?}"),
    }
    assert_eq!(
        link.scheduled(),
        SCHEDULED,
        "none of the refused call is scheduled"
    );
}

/// `send_at` on a closed link is refused as `Disconnected` with every packet returned and none
/// scheduled: a closed link's thread sends nothing more.
#[test]
fn send_at_on_a_closed_link_is_disconnected_and_returns_the_packets() {
    let link = super::unstarted_link();
    let note = |n: u32| note_on(u8::try_from(n).unwrap());
    link.close();
    assert!(link.is_closed());
    match link.schedule_send(link.now(), None, &[note(1), note(2)]) {
        Err(TrySendError::Disconnected(returned)) => assert_eq!(returned, [note(1), note(2)]),
        other => panic!("not refused as disconnected: {other:?}"),
    }
    assert_eq!(link.scheduled(), 0, "none of the refused call is scheduled");
}

/// Packets of `send_at` that wait for a time past the close are never sent: when `close` returns
/// they are counted in `unsent` and no longer scheduled.
#[test]
fn close_counts_the_packets_still_scheduled_as_unsent() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    let note = note_on(60);
    let later = rig.link.now() + A_MINUTE;
    rig.link.schedule_send(later, None, &[note, note]).unwrap();
    rig.link.schedule_send(later, None, &[note]).unwrap();
    assert_eq!(rig.link.scheduled(), 3);
    rig.link.close();
    assert_eq!(rig.link.unsent(), Losses::lost(3));
    assert_eq!(rig.link.scheduled(), 0);
}
