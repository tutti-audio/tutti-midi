//! Tests of the links of one concept: session reset.

use super::*;

/// The peer of the next `SessionReset` of `link`.
fn session_reset_peer<E: Role>(link: &Wired<E>) -> SocketAddr {
    next_event(link, |e| match e {
        Event::SessionReset { peer } => Some(*peer),
        _ => None,
    })
}

/// A Client's `session_reset` completes at both ends as a `SessionReset` event, and the Session is
/// Established again with UMP flowing.
/// Spec: m2-124/6.11#1
#[test]
fn a_clients_session_reset_completes_at_both_ends_and_the_session_carries_on() {
    let host = host(identity("Studio", "HOST-1"));
    let host_addr = host.local_addr().unwrap();
    let client = client(identity("Laptop", "CLIENT-1"), host_addr);
    established(&host);
    established(&client);

    client.session_reset().unwrap();
    assert_eq!(session_reset_peer(&host), seen_as(&client));
    assert_eq!(
        session_reset_peer(&client),
        SocketAddr::from(([127, 0, 0, 1], host_addr.port()))
    );
    assert_eq!(client.state(), session::State::EstablishedSession);
    client.send(&[note_on(60)]).unwrap();
    let received = next_event(&host, |e| match e {
        Event::Ump { packet, .. } => Some(*packet),
        _ => None,
    });
    assert_eq!(received, note_on(60));
}

/// A Host's `session_reset(peer)` completes at both ends as a `SessionReset` event.
/// Spec: m2-124/6.11#1
#[test]
fn a_hosts_session_reset_completes_at_both_ends() {
    let host = host(identity("Studio", "HOST-1"));
    let host_addr = host.local_addr().unwrap();
    let client = client(identity("Laptop", "CLIENT-1"), host_addr);
    established(&host);
    established(&client);

    host.session_reset(seen_as(&client)).unwrap();
    assert_eq!(session_reset_peer(&client).port(), host_addr.port());
    assert_eq!(session_reset_peer(&host), seen_as(&client));
    assert_eq!(
        host.state(seen_as(&client)),
        session::State::EstablishedSession
    );
}
