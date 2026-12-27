use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use tutti_midi_connection::tutti_midi_os::{Error, PortDirection};
use tutti_midi_connection::tutti_rt_notify::{Listener, Notifiers};
use tutti_midi_connection::{OutputConfig, OutputEvent};

use crate::system::{FaultySystem, port};
use crate::{HANG_GUARD, wait_until};

/// Whether a notification has come since the last call that returned `true`.
fn is_notified(listener: &mut Listener) -> bool {
    let mut context = Context::from_waker(Waker::noop());
    pin!(listener.notified()).poll(&mut context) == Poll::Ready(())
}

#[test]
fn every_listener_is_told_of_a_port_that_comes_and_goes() {
    let system = FaultySystem::default();
    let ports = system.open();
    let (notifiers, _tick) = Notifiers::new();
    let [mut first, mut second] = [(); 2].map(|()| {
        let (notifier, listener) = notifiers.notifier();
        ports.add_change_notifier(notifier);
        listener
    });
    let piano = port(1, "Piano", PortDirection::Output);

    system.list(std::slice::from_ref(&piano));
    wait_until(|| is_notified(&mut first));
    wait_until(|| is_notified(&mut second));
    assert_eq!(ports.list(), std::slice::from_ref(&piano));

    system.list(&[]);
    wait_until(|| is_notified(&mut first));
    wait_until(|| is_notified(&mut second));
    assert!(ports.list().is_empty());
}

#[test]
fn a_port_that_is_opened_is_no_change_of_the_list_and_a_failure_is() {
    let system = FaultySystem::default();
    let ports = system.open();
    let piano = port(1, "Piano", PortDirection::Output);
    let (notifiers, _tick) = Notifiers::new();
    let (notifier, mut listener) = notifiers.notifier();
    ports.add_change_notifier(notifier);
    system.list(std::slice::from_ref(&piano));
    wait_until(|| is_notified(&mut listener));

    // Each connection makes the thread look at the list again.
    for _ in 0..2 {
        let (opened, events) = std::sync::mpsc::channel();
        let config = OutputConfig::port(piano.identity.clone());
        let connection = ports.connect_output(config, move |event| {
            let _ = opened.send(event);
        });
        let event = events.recv_timeout(HANG_GUARD).expect("an event comes");
        assert!(matches!(event, OutputEvent::Opened(_)), "{event:?}");
        drop(connection);
        wait_until(|| system.count_open_outputs(&piano) == 0);
    }
    assert!(!is_notified(&mut listener));

    system.fail(Error::ResourceBusy);
    wait_until(|| is_notified(&mut listener));
}
