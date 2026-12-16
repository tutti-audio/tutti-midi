use super::super::arrival::rank;
use super::rig::*;
use super::*;

/// The link's queue ranks an `Ump` and a `Nak` lowest, the events of a Session next, and the events
/// that may leave hanging notes (M2-124 6.11, 7.2.4) highest.
#[test]
fn the_queue_ranks_data_then_session_events_then_events_that_may_leave_hanging_notes() {
    use tutti_network_midi::{nak, udp_payload::CommandCode, udp_payload::SequenceNumber};
    use tutti_ump::reserved::MaybeReserved;
    let peer: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let remote = tutti_network_midi::EndpointIdentity::new("Keys", "DEV-1").unwrap();
    let ump = Event::Ump {
        peer,
        packet: note_on(60),
    };
    let nak = Event::Nak {
        peer,
        reason: MaybeReserved::from(nak::Reason::Other),
        command_code: MaybeReserved::from(CommandCode::Ping),
    };
    let established = Event::Established { peer, remote };
    let reset = Event::SessionReset { peer };
    let lost = Event::UmpDataLost {
        peer,
        first: SequenceNumber::ZERO,
        count: Losses::lost(1),
    };
    let invitation = Event::Invitation {
        peer,
        remote: tutti_network_midi::EndpointIdentity::new("Keys", "DEV-1").unwrap(),
    };
    let closed = Event::Closed {
        peer,
        ended_by: tutti_network_midi::session::EndedBy::Local,
        reason: MaybeReserved::from(tutti_network_midi::bye::Reason::PowerDown),
    };
    let authentication_failed = Event::AuthenticationFailed {
        peer,
        state: tutti_network_midi::authentication::State::Secret(
            tutti_network_midi::authentication::SecretState::DigestNotCorrect,
        ),
    };
    let nonce_error = Event::CryptoNonceError {
        peer,
        error: tutti_network_midi::authentication::CryptoNonceError,
    };
    assert_eq!((rank(&ump), rank(&nak)), (0, 0));
    for session_event in [
        &established,
        &invitation,
        &closed,
        &authentication_failed,
        &nonce_error,
    ] {
        assert_eq!(rank(session_event), 1, "{session_event:?}");
    }
    assert_eq!((rank(&reset), rank(&lost)), (2, 2));
    // The top rank is the specification crate's classifier, and only it.
    for event in [
        &ump,
        &nak,
        &established,
        &invitation,
        &closed,
        &authentication_failed,
        &nonce_error,
        &reset,
        &lost,
    ] {
        assert_eq!(
            rank(event) == 2,
            event.may_leave_hanging_notes(),
            "{event:?}"
        );
    }
}

/// An event raised by a call is stamped with the time that call read, which is the `now` its
/// closure was given; events of one call share it and a later call's are not earlier.
#[test]
fn an_event_arrives_with_the_time_of_the_call_that_raised_it() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    let first = rig
        .link
        .with(|probe, now| {
            probe.raise(2);
            now
        })
        .unwrap();
    let second = rig
        .link
        .with(|probe, now| {
            probe.raise(1);
            now
        })
        .unwrap();
    let times: Vec<Instant> = std::iter::from_fn(|| rig.link.next_event())
        .map(|arrival| arrival.at)
        .collect();
    assert_eq!(times, [first, first, second]);
    assert!(first <= second);
}

/// An event a timer raises on the thread is stamped with the turn's reading, not before its
/// deadline and not after the link's clock when the hook is called.
#[test]
fn an_event_a_timer_raises_arrives_with_the_time_of_the_turn() {
    let mut alarm = Probe::new();
    alarm.rings = true;
    let rig = Rig::new(alarm, A_MINUTE);
    let due = rig.link.now() + Duration::from_millis(10);
    rig.link.with(|probe, _| probe.due = Some(due)).unwrap();
    rig.woken();
    let arrival = rig.link.next_event().expect("the timer raised an event");
    assert!(
        arrival.at >= due,
        "the turn that fired the timer is not early"
    );
    assert!(arrival.at <= rig.link.now());
}

/// A data event of the probe (an `Ump`), named by the port of its peer.
fn data(port: u16) -> Event {
    Event::Ump {
        peer: ([127, 0, 0, 1], port).into(),
        packet: note_on(60),
    }
}

/// A `SessionReset` of the probe, which may leave hanging notes, named by the port of its peer.
fn reset(port: u16) -> Event {
    Event::SessionReset {
        peer: ([127, 0, 0, 1], port).into(),
    }
}

/// An event of a Session's life of the probe, named by the port of its peer.
fn closed(port: u16) -> Event {
    Event::Closed {
        peer: ([127, 0, 0, 1], port).into(),
        ended_by: tutti_network_midi::session::EndedBy::Local,
        reason: tutti_ump::reserved::MaybeReserved::from(
            tutti_network_midi::bye::Reason::PowerDown,
        ),
    }
}

/// The ports of the events `link` returns, with their times.
fn read_all(link: &NetworkLink<Probe>) -> Vec<(u16, Instant)> {
    std::iter::from_fn(|| link.next_event())
        .map(|arrival| match arrival.event {
            Event::Ump { peer, .. } | Event::SessionReset { peer } | Event::Closed { peer, .. } => {
                (peer.port(), arrival.at)
            }
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

/// The queue is the link's one bounded queue (`EVENTS` entries): every event is stamped with the
/// reading of the call that took it from the endpoint, a data event that finds it full is
/// refused (`lost`), an event of a Session's life evicts the oldest data event (`evicted`), order
/// is kept, and `losses` adds the endpoint's own count.
/// Supersedes the earlier test that the link adds no cap of its own: the link has the cap now.
#[test]
fn a_full_queue_stamps_each_event_with_its_read_keeps_lifecycle_and_counts_the_losses() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    let first = rig
        .link
        .with(|probe, now| {
            for event in [data(1), data(2), data(3), closed(4)] {
                probe.push_event(event);
            }
            probe.lost = 7;
            now
        })
        .unwrap();
    assert_eq!(rig.link.losses(), Losses::lost(7), "nothing is dropped yet");
    let second = rig
        .link
        .with(|probe, now| {
            // The queue is full: `closed(5)` evicts data 1, data 6 is refused, `closed(7)` evicts data 2.
            for event in [closed(5), data(6), closed(7)] {
                probe.push_event(event);
            }
            now
        })
        .unwrap();
    assert!(first <= second);
    assert_eq!(
        rig.link.losses(),
        Losses::lost(7 + 1) + Losses::evicted(2),
        "the endpoint's 7, the refused data and the two evictions as one setting"
    );
    assert_eq!(
        read_all(&rig.link),
        [(3, first), (4, first), (5, second), (7, second)]
    );
}

/// A `SessionReset` ranks above an event of a Session's life and above data: at a full queue it
/// evicts a `Ump` and is never evicted for a `Closed`, which is dropped instead.
#[test]
fn a_session_reset_is_kept_at_a_full_queue_before_data_and_session_events() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    rig.link
        .with(|probe, _| {
            for event in [data(1), reset(2), closed(3), reset(4)] {
                probe.push_event(event);
            }
        })
        .unwrap();
    rig.link
        .with(|probe, _| {
            // Full: reset 5 evicts data 1; a Ump is refused; closed 6 evicts closed 3 (rank 1, the lowest left).
            for event in [reset(5), data(7), closed(6)] {
                probe.push_event(event);
            }
        })
        .unwrap();
    let ports: Vec<u16> = read_all(&rig.link)
        .into_iter()
        .map(|(port, _)| port)
        .collect();
    assert_eq!(ports, [2, 4, 5, 6]);
    assert_eq!(rig.link.losses(), Losses::lost(1) + Losses::evicted(2));
}

/// Where no event of a Session's life is waiting, one that finds the queue full evicts the oldest
/// event, so it is never refused.
#[test]
fn an_event_of_a_sessions_life_is_kept_when_the_queue_has_only_such_events() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    rig.link
        .with(|probe, _| {
            for port in 1..=EVENTS as u16 + 1 {
                probe.push_event(closed(port));
            }
        })
        .unwrap();
    let ports: Vec<u16> = read_all(&rig.link)
        .into_iter()
        .map(|(port, _)| port)
        .collect();
    assert_eq!(ports, [2, 3, 4, 5]);
    assert_eq!(rig.link.losses(), Losses::evicted(1));
}

/// The times of the arrivals never go backwards, whether the thread or a call took the events.
#[test]
fn the_times_of_the_arrivals_never_go_backwards() {
    let mut ringing = Probe::new();
    ringing.rings = true;
    let rig = Rig::new(ringing, A_MINUTE);
    let mut times = Vec::new();
    for round in 0..8 {
        let due = rig.link.now() + Duration::from_millis(1);
        rig.link
            .with(|probe, now| {
                probe.push_event(data(round));
                probe.due = Some(due.max(now));
            })
            .unwrap();
        // Take what the thread's timer raised, or the call's own event, in between.
        until(|| {
            let read = read_all(&rig.link);
            let taken = !read.is_empty();
            times.extend(read.into_iter().map(|(_, at)| at));
            taken
        });
    }
    assert!(times.len() >= 8);
    assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");
}

/// `next_event` answers at once: a link with nothing queued yields `None` and does not wait.
#[test]
fn next_event_does_not_wait_for_an_event() {
    let rig = Rig::new(Probe::new(), A_MINUTE);
    assert!(rig.link.next_event().is_none());
    rig.link.with(|probe, _| probe.raise(1)).unwrap();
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
        .with(|probe, now| probe.due = Some(now + Duration::from_millis(30)))
        .unwrap();
    assert_eq!(rig.wait_for(session_reset_peer), RING.parse().unwrap());
}
