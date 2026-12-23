use super::rig::*;
use super::*;

/// The hook is called after a UDP packet arrives, and the event it announces is there to read.
/// Spec: the hook's call is what an application waits on instead of polling.
#[test]
fn notify_fires_after_a_udp_packet_arrives_and_the_event_is_queued() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, A_MINUTE);
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    rig.woken();
    assert_eq!(
        rig.link
            .next_event()
            .and_then(|arrival| session_reset_peer(&arrival.event)),
        Some(other.local_addr().unwrap()),
        "the event is queued before the hook is called"
    );
}

/// The hook is called when a timer falls due, with no UDP packet, and the event is there to read.
#[test]
fn notify_fires_when_a_timer_raises_an_event() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let rig = Rig::new(alarm, A_MINUTE);
    rig.link
        .with_endpoint(|probe, now| probe.due = Some(now + Duration::from_millis(10)))
        .unwrap();
    rig.woken();
    assert_eq!(
        rig.link
            .next_event()
            .and_then(|arrival| session_reset_peer(&arrival.event)),
        Some(RING.parse().unwrap())
    );
}

/// The hook runs on the link's own thread, which has its name, and not on the caller's.
#[test]
fn notify_runs_on_the_link_thread_which_is_named() {
    let mut echo = Probe::new();
    echo.echoes = true;
    let rig = Rig::new(echo, A_MINUTE);
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.send_to(b"x", rig.link.local_addr().unwrap()).unwrap();
    rig.woken();
    assert_eq!(
        rig.threads.lock().unwrap().first(),
        Some(&Some("tutti-network-midi-udp".to_owned()))
    );
}
