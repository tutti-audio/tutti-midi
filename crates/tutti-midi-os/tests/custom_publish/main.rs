//! Publishing through a custom backend: the call needs the process's main thread, which the default
//! test harness never runs on, so this target sets `harness = false` and runs its cases on
//! `main()`, as `tutti-rt-main-thread`'s own tests do. The marker is made safely, by
//! `MainThreadMarker::new`. It answers `--list` and a case name as libtest does.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::sync::atomic::Ordering;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tutti_midi_os::custom::Context;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tutti_midi_os::tutti_rt_main_thread::MainThreadMarker;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tutti_midi_os::tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tutti_midi_os::tutti_ump::midi1::device_inquiry::IdentityReply;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tutti_midi_os::tutti_ump::stream::{EndpointName, Protocol};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tutti_midi_os::{Builder, Error, PortDirection, PortId};

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[path = "../custom/loopback.rs"]
#[expect(
    dead_code,
    reason = "the file is the custom suite's backend, of which this target uses a part"
)]
mod loopback;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use loopback::{Minimal, NOTE, Rig, port};

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn endpoint() -> Endpoint {
    Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi1)
        .identity(IdentityReply::MIDI2_NON_COMMERCIAL)
        .name(EndpointName::new("Loop").unwrap())
        .build()
        .unwrap()
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// A backend that publishes nothing refuses by name, and the client's call is `Unsupported`.
fn a_backend_that_publishes_nothing_refuses_by_name() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let client = Builder::new()
        .custom(|_: Context| Ok(Minimal))
        .open()
        .unwrap();
    assert!(matches!(
        client.publish(main, &endpoint()),
        Err(Error::Unsupported(_))
    ));
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// An Endpoint that does not say who it is is refused by name, and the backend is not asked: the
/// same backend that publishes nothing answers `Unsupported` when it is.
fn an_endpoint_with_no_device_identity_is_not_published() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let client = Builder::new()
        .custom(|_: Context| Ok(Minimal))
        .open()
        .unwrap();
    let anonymous = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi1)
        .build()
        .unwrap();
    assert!(matches!(
        client.publish(main, &anonymous),
        Err(Error::NoDeviceIdentity)
    ));
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// A published Endpoint reads what others write through its sink and sends through its output, and
/// its port is not in the client's list.
fn a_published_endpoint_reads_and_sends_through_its_sinks() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let rig = Rig::open(vec![port(1, PortDirection::Input)]);
    let published = rig.client.publish(main, &endpoint()).unwrap();
    assert_eq!(published.port(), PortId::from(1000));
    assert_eq!(published.protocol(), Protocol::Midi1);
    assert!(
        rig.client
            .ports()
            .iter()
            .all(|port| port.id != published.port())
    );
    rig.loopback().deliver(published.port(), NOTE);
    assert_eq!(published.next_event().unwrap().ump, NOTE);
    published.send(&[NOTE]).unwrap();
    assert_eq!(rig.shared.sent.lock().unwrap().len(), 1);
    assert!(published.as_custom::<loopback::LoopInput>().is_some());
    published.close().unwrap();
    assert_eq!(rig.shared.handle_closes.load(Ordering::SeqCst), 2);
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// A MIDI 1.0 Endpoint takes the message types its Protocol uses: Type 0x4 is counted lost.
fn a_midi1_endpoint_counts_what_it_cannot_take() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let rig = Rig::open(Vec::new());
    let published = rig.client.publish(main, &endpoint()).unwrap();
    let sink = rig.loopback().sink_of(published.port());
    sink.push(tutti_midi_os::Arrival::new(loopback::NOTE_2, sink.now()));
    assert!(published.next_event().is_none());
    assert_eq!(published.losses().lost, 1);
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// A virtual Endpoint whose close panics is contained, as a port's is.
fn a_virtual_endpoint_close_that_panics_is_contained() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let rig = Rig::open(Vec::new());
    let published = rig.client.publish(main, &endpoint()).unwrap();
    rig.shared.handle_close_panics.store(true, Ordering::SeqCst);
    assert!(matches!(published.close(), Err(Error::Panicked)));
    assert!(matches!(rig.client.error(), Some(Error::Panicked)));
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// The halves of an Endpoint cross threads while the Endpoint stays: a sender sends and a receiver
/// reads from another thread, and after the Endpoint is closed a send is refused as closed.
fn the_halves_send_and_read_from_another_thread() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let rig = Rig::open(Vec::new());
    let published = rig.client.publish(main, &endpoint()).unwrap();
    let sender = published.sender();
    let receiver = published.receiver();
    rig.loopback().deliver(published.port(), NOTE);
    std::thread::spawn({
        let sender = sender.clone();
        move || sender.send(&[NOTE])
    })
    .join()
    .expect("the sending thread ran")
    .unwrap();
    assert_eq!(rig.shared.sent.lock().unwrap().len(), 1);
    let read = std::thread::spawn(move || receiver.next_event())
        .join()
        .expect("the reading thread ran");
    assert_eq!(read.unwrap().ump, NOTE);
    published.close().unwrap();
    assert!(sender.is_closed());
    assert!(matches!(sender.send(&[NOTE]), Err(Error::Closed)));
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
/// Dropping the Endpoint releases both of the backend's objects while a clone of its sender is
/// alive, and the sender's next send is refused as closed.
fn dropping_the_endpoint_releases_it_while_a_sender_lives() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let rig = Rig::open(Vec::new());
    let published = rig.client.publish(main, &endpoint()).unwrap();
    let sender = published.sender();
    drop(published);
    assert_eq!(rig.shared.releases.load(Ordering::SeqCst), 2);
    assert!(sender.is_closed());
    assert!(matches!(sender.send(&[NOTE]), Err(Error::Closed)));
    assert_eq!(rig.shared.sent.lock().unwrap().len(), 0);
}

/// What a `TestSystem` does with a published Endpoint: it is one more port, which the test plays
/// and reads, and which goes with the Endpoint.
#[cfg(all(
    feature = "test-system",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
fn a_test_system_plays_and_reads_what_is_published() {
    let main = MainThreadMarker::new().expect("main runs on the main thread");
    let system = tutti_midi_os::testing::TestSystem::new();
    let client = system.builder().open().unwrap();
    assert_eq!(system.published(), []);
    let published = client.publish(main, &endpoint()).unwrap();

    let port = system.published().remove(0);
    assert_eq!(port.id, published.port());
    assert_eq!(port.name, "Loop");
    assert_eq!(port.direction, PortDirection::Bidirectional);
    assert_eq!(port.protocol, Some(Protocol::Midi1));
    assert!(client.ports().is_empty());

    assert!(system.receive(&port, &[NOTE]));
    assert_eq!(published.next_event().unwrap().ump, NOTE);
    let sent = system.sent(&port);
    let sender = published.sender();
    // A Protocol of MIDI 1.0 takes no message of MIDI 2.0.
    assert!(sender.takes(NOTE));
    assert!(!sender.takes(loopback::NOTE_2));
    sender.send(&[NOTE]).unwrap();
    assert_eq!(sent.try_recv().map(|(_, packet)| packet), Ok(NOTE));

    drop(published);
    assert_eq!(system.published(), []);
    assert!(!system.receive(&port, &[NOTE]));
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn main() {
    let cases: &[(&str, fn())] = &[
        (
            "an_endpoint_with_no_device_identity_is_not_published",
            an_endpoint_with_no_device_identity_is_not_published,
        ),
        (
            "a_backend_that_publishes_nothing_refuses_by_name",
            a_backend_that_publishes_nothing_refuses_by_name,
        ),
        (
            "a_published_endpoint_reads_and_sends_through_its_sinks",
            a_published_endpoint_reads_and_sends_through_its_sinks,
        ),
        (
            "a_midi1_endpoint_counts_what_it_cannot_take",
            a_midi1_endpoint_counts_what_it_cannot_take,
        ),
        (
            "the_halves_send_and_read_from_another_thread",
            the_halves_send_and_read_from_another_thread,
        ),
        (
            "dropping_the_endpoint_releases_it_while_a_sender_lives",
            dropping_the_endpoint_releases_it_while_a_sender_lives,
        ),
        (
            "a_virtual_endpoint_close_that_panics_is_contained",
            a_virtual_endpoint_close_that_panics_is_contained,
        ),
        #[cfg(feature = "test-system")]
        (
            "a_test_system_plays_and_reads_what_is_published",
            a_test_system_plays_and_reads_what_is_published,
        ),
    ];
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            for (name, _) in cases {
                println!("{name}: test");
            }
        }
        return;
    }
    let exact = args.iter().any(|a| a == "--exact");
    let filters: Vec<&str> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .collect();
    for (name, case) in cases {
        let chosen = filters.is_empty()
            || filters
                .iter()
                .any(|f| if exact { name == f } else { name.contains(f) });
        if chosen {
            case();
            println!("test {name} ... ok");
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn main() {}
