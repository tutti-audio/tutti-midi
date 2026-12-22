//! Tests of the links of one concept: queue.

use super::*;

/// A Host that is not read fills its one queue (3 entries) and then keeps the events of a
/// Session's life before the data: data past the cap is refused and counted `lost`, a `Closed`
/// evicts the oldest data event and is counted `evicted`, the order is the order they arrived in,
/// the times never go backwards and are no later than the link's clock, and `losses` is the one
/// setting.
/// Spec: m2-124/7.1#1
#[test]
fn a_host_that_is_not_read_keeps_its_sessions_life_before_data_past_its_cap() {
    let host = host_with(
        builder().admit_all().event_capacity(3),
        identity("Studio", "HOST-1"),
    );
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    let peer = seen_as(&client);
    wait_until(|| host.state(peer) == session::State::EstablishedSession);
    wait_until(|| client.state() == session::State::EstablishedSession);

    // `Established` and the first two UMP fill the queue; the other four are refused.
    for note in 60..66 {
        client.send(&[note_on(note)]).unwrap();
    }
    wait_until(|| host.losses().lost == 4);
    assert_eq!(host.losses(), Losses::lost(4));

    // The Bye evicts the oldest data event, the first UMP.
    client.close_session().unwrap();
    wait_until(|| host.losses().evicted == 1);
    let arrivals: Vec<_> = std::iter::from_fn(|| host.next_event()).collect();
    assert_eq!(host.losses(), Losses::lost(4) + Losses::evicted(1));
    assert!(matches!(arrivals[0].event, Event::Established { .. }));
    assert!(matches!(&arrivals[1].event, Event::Ump { packet, .. } if *packet == note_on(61)));
    assert!(matches!(arrivals[2].event, Event::Closed { .. }));
    assert_eq!(arrivals.len(), 3);
    assert!(
        arrivals
            .windows(2)
            .all(|pair| pair[0].queued_at <= pair[1].queued_at)
    );
    assert!(arrivals[2].queued_at <= host.now());
}
