use super::rig::*;
use super::*;

/// `next_event` answers at once: a link with nothing queued yields `None` and does not wait.
#[test]
fn next_event_does_not_wait_for_an_event() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    assert!(rig.link.next_event().is_none());
    rig.link
        .with_endpoint(|probe, now| probe.raise(1, now))
        .unwrap();
    assert!(rig.link.next_event().is_some());
    assert!(
        rig.link.next_event().is_none(),
        "a taken event is not read again"
    );
}

/// An event an endpoint raises when its deadline passes, with no UDP packet, reaches `next_event`.
#[test]
fn a_deadline_that_passes_raises_its_event() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let rig = Rig::new(alarm, MAX_WAIT);
    rig.link
        .with_endpoint(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
        .unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), RING.parse().unwrap());
}
