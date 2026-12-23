use super::*;
use crate::port_table::PortTable;
use crate::test_support::Fixture;
use crate::{Builder, Event};

fn listing() -> Listing {
    Listing::new(Fixture::new(&Builder::new()).context)
}

fn endpoint(id: &str, name: &str) -> Endpoint {
    Endpoint {
        id: id.to_owned(),
        name: name.to_owned(),
        info: Err(Binding::Closed),
    }
}

fn listed_ports(applied: Applied) -> Vec<Port> {
    match applied {
        Applied::List(ports) => ports,
        other => panic!("the list: {other:?}"),
    }
}

/// The events a client's table reports for a list: what `Context::list` queues.
fn events(table: &mut PortTable, ports: Vec<Port>) -> Vec<Event> {
    let mut events = table.update(ports, |_| false);
    events.extend(table.finish_listing());
    events
}

/// Endpoints reported as added before the first pass is done change nothing the client sees; the
/// pass being done gives the whole list, which the client reports as a `Present` for each port and
/// then `Ready`.
#[test]
fn the_list_is_given_when_the_first_pass_is_done_and_ready_follows_the_ports() {
    let mut listing = listing();
    assert!(matches!(
        listing.apply(Ok(Notification::Added(endpoint("a", "A")))),
        Applied::Unchanged
    ));
    assert!(matches!(
        listing.apply(Ok(Notification::Added(endpoint("b", "B")))),
        Applied::Unchanged
    ));
    let ports = listed_ports(listing.apply(Ok(Notification::EnumerationCompleted)));
    assert_eq!(ports.len(), 2);
    let mut table = PortTable::default();
    let reported = events(&mut table, ports);
    assert!(matches!(reported.last(), Some(Event::Ready)));
    assert_eq!(
        reported
            .iter()
            .filter(|event| matches!(event, Event::Present(_)))
            .count(),
        2
    );
}

/// After the first pass each change gives the whole list: an update that renames a port is a
/// `Present` again, a removal is a `Gone`, and a removal of what was never listed is nothing.
#[test]
fn a_change_after_the_first_pass_gives_the_list_and_a_removal_is_gone() {
    let mut listing = listing();
    listing.apply(Ok(Notification::Added(endpoint("a", "A"))));
    let mut table = PortTable::default();
    events(
        &mut table,
        listed_ports(listing.apply(Ok(Notification::EnumerationCompleted))),
    );
    let renamed = listed_ports(listing.apply(Ok(Notification::Updated(endpoint("a", "A2")))));
    let reported = events(&mut table, renamed);
    assert!(matches!(&reported[..], [Event::Present(port)] if port.name == "A2"));
    let handle = table.ports()[0].id;
    let removed = listed_ports(listing.apply(Ok(Notification::Removed("a".to_owned()))));
    assert!(removed.is_empty());
    assert!(matches!(&events(&mut table, removed)[..], [Event::Gone(gone)] if *gone == handle));
    assert!(matches!(
        listing.apply(Ok(Notification::Removed("never".to_owned()))),
        Applied::Unchanged
    ));
}

/// A removal before the first pass is done is not reported: the client has not been given the
/// port yet; and an endpoint that comes back has the handle it had.
#[test]
fn an_endpoint_that_comes_back_has_its_handle() {
    let mut listing = listing();
    listing.apply(Ok(Notification::Added(endpoint("a", "A"))));
    assert!(matches!(
        listing.apply(Ok(Notification::Removed("a".to_owned()))),
        Applied::Unchanged
    ));
    let first = listed_ports(listing.apply(Ok(Notification::EnumerationCompleted)));
    assert!(first.is_empty());
    let back = listed_ports(listing.apply(Ok(Notification::Added(endpoint("a", "A")))));
    let gone = listed_ports(listing.apply(Ok(Notification::Removed("a".to_owned()))));
    assert!(gone.is_empty());
    let again = listed_ports(listing.apply(Ok(Notification::Added(endpoint("a", "A")))));
    assert_eq!(back[0].id, again[0].id);
}

/// The monitor stopping ends the client, and so does a change that could not be read.
#[test]
fn the_endpoint_monitor_stopping_ends_the_client() {
    let mut listing = listing();
    assert!(matches!(
        listing.apply(Err(Binding::MonitorStopped)),
        Applied::Ended(Error::Unavailable(Unavailable::ServiceNotRunning))
    ));
    assert!(matches!(
        listing.apply(Err(Binding::Closed)),
        Applied::Ended(Error::Os { .. })
    ));
}

/// A listing delivered after the client failed, timed out or closed queues no event and calls no
/// hook.
#[test]
fn a_listing_delivered_after_the_client_ended_queues_nothing() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::notify::Notify;

    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let fixture = Fixture::with_hook(
        &Builder::new(),
        Some(Notify::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        })),
    );
    let mut listing = Listing::new(fixture.context.clone());
    fixture
        .context
        .fail(Error::timed_out("the Windows MIDI service to start"));
    let after_failing = calls.load(Ordering::SeqCst);
    listing.deliver(Ok(Notification::Added(endpoint("a", "A"))));
    listing.deliver(Ok(Notification::EnumerationCompleted));
    assert!(fixture.core.next_event().is_none());
    assert!(fixture.core.ports().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), after_failing);
}
