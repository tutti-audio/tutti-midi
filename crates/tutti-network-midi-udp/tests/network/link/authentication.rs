//! Tests of the links of one concept: authentication.

use super::*;

/// A Client holding the secret a Host demands is admitted without the application's answer.
/// Spec: m2-124/6.9#1
#[test]
fn a_client_with_the_shared_secret_authenticates_against_a_host_that_demands_it() {
    let host = host_with(
        builder().shared_secret("1234"),
        identity("Studio", "HOST-1"),
    );
    let (builder, woken) = wire(builder().secret("1234"));
    let link = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&link), identity("Studio", "HOST-1"));
}

/// Spec: m2-124/6.10#1
#[test]
fn a_client_with_a_user_authenticates_against_a_host_that_lists_it() {
    let host = host_with(
        builder().users([("grace", "hopper"), ("ada", "lovelace")]),
        identity("Studio", "HOST-1"),
    );
    let (builder, woken) = wire(builder().user("ada", "lovelace"));
    let link = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };
    assert_eq!(established(&host), identity("Laptop", "CLIENT-1"));
    assert_eq!(established(&link), identity("Studio", "HOST-1"));
}

/// `admit_all` admits an Invitation with no `accept`: the Session is established at both ends
/// though the application never answers an Invitation event.
/// Spec: m2-124/6.4#1
#[test]
fn admit_all_establishes_a_session_with_no_answer_from_the_application() {
    let host = host_with(builder().admit_all(), identity("Studio", "HOST-1"));
    let client = client(identity("Laptop", "CLIENT-1"), host.local_addr().unwrap());
    assert_eq!(established(&client), identity("Studio", "HOST-1"));
    assert_eq!(host.session_count(), 1);
}

/// The default Host leaves every admission to the application: an Invitation is reported as an
/// Invitation event, the Client waits, and `accept` opens the Session.
/// Spec: m2-124/6.4#1
#[test]
fn a_default_host_admits_a_client_only_when_the_application_accepts() {
    let host = host_with(Builder::new(), identity("Studio", "HOST-1"));
    let (builder, woken) = wire(Builder::new());
    let client = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };

    let peer = next_event(&host, |e| match e {
        Event::Invitation { peer, .. } => Some(*peer),
        _ => None,
    });
    assert_eq!(peer, seen_as(&client));
    assert_eq!(host.state(peer), session::State::PendingInvitation);
    assert_eq!(client.state(), session::State::PendingInvitation);
    host.accept(peer).unwrap();
    established(&client);
    established(&host);
}

/// `reject` refuses the Invitation: the Client is told "user did not accept session".
/// Spec: m2-124/6.16#1
#[test]
fn a_host_that_declines_an_invitation_tells_the_client_the_user_did_not_accept() {
    let host = host_with(Builder::new(), identity("Studio", "HOST-1"));
    let (builder, woken) = wire(Builder::new());
    let client = Wired {
        link: builder
            .connect(host.local_addr().unwrap(), identity("Laptop", "CLIENT-1"))
            .unwrap(),
        woken,
    };
    let peer = next_event(&host, |e| match e {
        Event::Invitation { peer, .. } => Some(*peer),
        _ => None,
    });
    host.reject(peer).unwrap();
    let closed = next_event(&client, |e| match e {
        Event::Closed {
            ended_by, reason, ..
        } => Some((*ended_by, *reason)),
        _ => None,
    });
    assert_eq!(
        closed,
        (
            EndedBy::Remote,
            MaybeReserved::from(bye::Reason::UserDidNotAccept)
        )
    );
}

/// A builder's `max_sessions` reaches the Host: with one Session allowed, the second Client is
/// turned away with Bye "Too many opened sessions" (M2-124 section 8, Table 27).
/// Spec: m2-124/8#4
#[test]
fn a_max_sessions_override_turns_the_second_client_away() {
    let host = host_with(
        builder().admit_all().max_sessions(1),
        identity("Studio", "HOST-1"),
    );
    let address = host.local_addr().unwrap();
    let first = client(identity("Laptop", "CLIENT-1"), address);
    established(&first);
    let second = client(identity("Tablet", "CLIENT-2"), address);
    let reason = next_event(&second, |e| match e {
        Event::Closed { reason, .. } => Some(*reason),
        _ => None,
    });
    assert_eq!(
        reason,
        MaybeReserved::from(bye::Reason::TooManyOpenedSessions)
    );
    assert_eq!(host.session_count(), 1);
}
