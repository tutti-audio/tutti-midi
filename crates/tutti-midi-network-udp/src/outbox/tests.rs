use super::*;
use std::net::SocketAddr;

fn transmit(tag: u8) -> Transmit {
    Transmit {
        to: SocketAddr::from(([127, 0, 0, 1], 9)),
        datagram: vec![tag],
    }
}

/// An endpoint that only holds datagrams to hand out.
struct Queue(std::collections::VecDeque<Transmit>);

impl NetworkEndpoint for Queue {
    fn on_message(&mut self, _: SocketAddr, _: &[u8], _: web_time::Instant) {}
    fn on_timeout(&mut self, _: web_time::Instant) {}
    fn poll_transmit(&mut self) -> Option<Transmit> {
        self.0.pop_front()
    }
    fn poll_event(&mut self) -> Option<tutti_midi_network::Event> {
        None
    }
    fn dropped(&self) -> Losses {
        Losses::ZERO
    }
    fn deadline(&self) -> Option<web_time::Instant> {
        None
    }
    fn close_all(&mut self, _: web_time::Instant) {}
}

/// Takes `tags` from an endpoint that queued them in this order.
fn take(outbox: &mut Outbox, tags: &[u8]) {
    let mut queue = Queue(tags.iter().copied().map(transmit).collect());
    outbox.take_from(&mut queue);
    assert!(queue.0.is_empty(), "the endpoint is drained");
}

fn taken(tags: &[u8]) -> Outbox {
    let mut outbox = Outbox::new();
    take(&mut outbox, tags);
    outbox
}

#[test]
fn the_datagrams_are_sent_in_the_order_the_endpoint_queued_them() {
    let mut outbox = taken(&[1, 2, 3, 4]);
    let mut sent = Vec::new();
    outbox
        .send(|t| {
            sent.push(t.datagram[0]);
            Ok(())
        })
        .unwrap();
    assert_eq!(sent, [1, 2, 3, 4]);
    assert_eq!(outbox.sends_failed(), Losses::ZERO);
}

#[test]
fn a_datagram_refused_for_its_destination_is_counted_and_the_rest_still_go() {
    let mut outbox = taken(&[1, 2, 3, 4, 5]);
    let mut sent = Vec::new();
    outbox
        .send(|t| match t.datagram[0] {
            2 => Err(io::ErrorKind::HostUnreachable.into()),
            4 => Err(io::ErrorKind::ConnectionRefused.into()),
            tag => {
                sent.push(tag);
                Ok(())
            }
        })
        .unwrap();
    assert_eq!(sent, [1, 3, 5]);
    assert_eq!(outbox.sends_failed(), Losses::lost(2));
}

#[test]
fn the_count_of_refused_sends_accumulates_across_turns() {
    let mut outbox = Outbox::new();
    for _ in 0..3 {
        take(&mut outbox, &[1]);
        outbox
            .send(|_| Err(io::ErrorKind::NetworkUnreachable.into()))
            .unwrap();
    }
    assert_eq!(outbox.sends_failed(), Losses::lost(3));
}

#[test]
fn a_socket_error_is_returned_and_ends_the_sending_of_the_rest() {
    let mut outbox = taken(&[1, 2, 3]);
    let mut tried = Vec::new();
    let error = outbox
        .send(|t| {
            tried.push(t.datagram[0]);
            if t.datagram[0] == 2 {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(tried, [1, 2]);
    assert_eq!(outbox.sends_failed(), Losses::ZERO);
    // Nothing is left to send again.
    outbox.send(|_| panic!("nothing is queued")).unwrap();
}
