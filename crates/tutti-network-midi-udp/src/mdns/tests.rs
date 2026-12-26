use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tutti_network_midi::discovery::{TXT_KEY_PRODUCT_INSTANCE_ID, TXT_KEY_UMP_ENDPOINT_NAME};

fn removed(name: &str) -> ServiceEvent {
    ServiceEvent::ServiceRemoved(
        SERVICE_TYPE.to_owned(),
        format!("{name}._midi2._udp.local."),
    )
}

/// A shared state with a queue of `capacity` and a hook that counts its calls.
fn shared(capacity: usize) -> (Shared, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    (
        Shared {
            hosts: ArrayQueue::new(capacity),
            hosts_lost: shared_counter().0,
            state: Mutex::new(State {
                failed: None,
                closing: false,
            }),
            notify: Some(Notify(Arc::new(move || {
                counted.fetch_add(1, Ordering::Relaxed);
            }))),
        },
        calls,
    )
}

/// What a pump leaves queued, as the full names of the removed Hosts.
fn queued_names(shared: &Shared) -> Vec<String> {
    std::iter::from_fn(|| shared.hosts.pop())
        .map(|event| match event {
            HostEvent::Removed { fullname } => fullname,
            other => panic!("not a removal: {other:?}"),
        })
        .collect()
}

/// Events that name no Host are skipped, the rest are queued oldest first with one call of the hook
/// each, and the pump returns when the daemon's events have ended.
#[test]
fn the_pump_queues_the_host_events_in_order_and_calls_the_hook_for_each() {
    let (shared, calls) = shared(8);
    let mut events = vec![
        ServiceEvent::SearchStarted(SERVICE_TYPE.to_owned()),
        removed("Keys"),
        ServiceEvent::SearchStopped(SERVICE_TYPE.to_owned()),
        removed("Synth"),
    ]
    .into_iter();
    pump(|| events.next(), &shared);
    assert_eq!(
        queued_names(&shared),
        ["Keys._midi2._udp.local.", "Synth._midi2._udp.local."]
    );
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(shared.hosts_lost.reader().get(), Losses::ZERO);
}

/// A full queue drops the event and counts it; the oldest events stay.
#[test]
fn a_full_queue_drops_the_newest_event_and_counts_it() {
    let (shared, _) = shared(2);
    let mut events = vec![removed("A"), removed("B"), removed("C"), removed("D")].into_iter();
    pump(|| events.next(), &shared);
    assert_eq!(
        queued_names(&shared),
        ["A._midi2._udp.local.", "B._midi2._udp.local."]
    );
    assert_eq!(shared.hosts_lost.reader().get(), Losses::lost(2));
}

/// The room is taken when the queue is built and the queue never holds more than it.
#[test]
fn the_queue_holds_no_more_than_its_capacity() {
    let (shared, _) = shared(4);
    let names: Vec<String> = (0..100).map(|n| format!("Host{n}")).collect();
    let mut events = names.iter().map(|name| removed(name));
    pump(|| events.next(), &shared);
    assert_eq!(shared.hosts.capacity(), 4);
    assert_eq!(shared.hosts.len(), 4);
    assert_eq!(shared.hosts_lost.reader().get(), Losses::lost(96));
}

/// The thread's end is recorded and announced, unless the browser is being dropped.
#[test]
fn the_end_of_the_thread_is_recorded_unless_the_browser_is_closing() {
    let (shared, _) = shared(1);
    assert!(shared.end(Error::Panicked));
    assert!(matches!(shared.state.lock().failed, Some(Error::Panicked)));
    let (closing, _) = self::shared(1);
    closing.state.lock().closing = true;
    assert!(!closing.end(Error::Panicked));
    assert!(closing.state.lock().failed.is_none());
}

/// A capacity of zero is refused before a daemon starts.
#[test]
fn a_zero_event_capacity_is_refused_before_any_daemon_starts() {
    let refused = Builder::new().event_capacity(0).browse().unwrap_err();
    assert!(matches!(
        refused,
        Error::InvalidInput {
            setting: "event_capacity",
            ..
        }
    ));
    assert_eq!(refused.to_string(), "event_capacity: at least 1");
}

#[test]
fn the_handles_are_send_and_sync() {
    fn assert_traits<T: Send + Sync>() {}
    assert_traits::<Browser>();
    assert_traits::<Advertisement>();
    assert_traits::<Builder>();
}

/// A removal is the Host's full name; a search that starts says nothing of any Host.
#[test]
fn a_removal_names_the_host_and_a_search_start_names_none() {
    let removed = ServiceEvent::ServiceRemoved(
        SERVICE_TYPE.to_owned(),
        "Keys._midi2._udp.local.".to_owned(),
    );
    assert!(matches!(
        host_event(removed),
        Some(HostEvent::Removed { fullname }) if fullname == "Keys._midi2._udp.local."
    ));
    assert!(host_event(ServiceEvent::SearchStarted(SERVICE_TYPE.to_owned())).is_none());
    assert!(host_event(ServiceEvent::SearchStopped(SERVICE_TYPE.to_owned())).is_none());
}

fn identity(name: &str, id: &str) -> EndpointIdentity {
    tutti_network_midi::discovery::identity_from_txt(name, id).unwrap()
}

/// Spec: m2-124/3.1#5
#[test]
fn a_host_publishes_each_address_it_is_given_or_every_address_of_the_machine() {
    let v4: IpAddr = "192.0.2.7".parse().unwrap();
    let v6: IpAddr = "2001:db8::1".parse().unwrap();
    let given = service_info(&identity("Keys", "DEV-1"), "keys", &[v4, v6], 5004).unwrap();
    assert_eq!(given.get_addresses(), &[v4, v6].into());
    assert!(!given.is_addr_auto());
    let none = service_info(&identity("Keys", "DEV-1"), "keys", &[], 5004).unwrap();
    assert!(none.get_addresses().is_empty());
    assert!(none.is_addr_auto(), "no address given: the machine's own");
}

/// Spec: m2-124/3.2#3
#[test]
fn the_srv_record_has_the_port_the_host_listens_on() {
    let info = service_info(&identity("Keys", "DEV-1"), "keys", &[], 5004).unwrap();
    assert_eq!(info.get_port(), 5004);
    assert_eq!(info.get_hostname(), "keys.local.");
}

/// Spec: m2-124/4.2#2
#[test]
fn hosts_of_one_hostname_have_distinct_service_instance_names() {
    let fullname = |name: &str, id: &str| {
        service_info(&identity(name, id), "workbench", &[], 5004)
            .unwrap()
            .get_fullname()
            .to_owned()
    };
    let keys = fullname("Keys", "DEV-1");
    let synth = fullname("Synth", "DEV-1");
    let other_device = fullname("Keys", "DEV-2");
    assert_eq!(keys, "DEV-1-Keys._midi2._udp.local.");
    assert!(keys != synth && keys != other_device && synth != other_device);
}

/// A hostname is published in the `.local.` domain, and one that is not ASCII is refused.
/// Spec: m2-124/4.3#1
#[test]
fn a_published_hostname_is_in_the_local_domain_and_ascii() {
    let info = service_info(&identity("Keys", "DEV-1"), "synth.local", &[], 5004).unwrap();
    assert_eq!(info.get_hostname(), "synth.local.");
    assert!(matches!(
        service_info(&identity("Keys", "DEV-1"), "syn\u{e9}th", &[], 5004),
        Err(Error::Hostname(_))
    ));
}

/// Spec: m2-124/4.6#1
#[test]
fn a_hosts_service_ttl_is_at_most_one_minute() {
    let info = service_info(&identity("Keys", "DEV-1"), "keys", &[], 5004).unwrap();
    assert!(info.get_host_ttl() <= 60);
    assert!(info.get_other_ttl() <= 60);
}

/// Spec: m2-124/4.4#1
#[test]
fn the_published_record_carries_the_txt_properties_of_the_identity() {
    let host = identity("MIDI Workbench", "173ACEHDI3nVAUiFH");
    let info = service_info(&host, "workbench", &[], 5004).unwrap();
    assert_eq!(info.get_type(), SERVICE_TYPE);
    assert_eq!(
        info.get_property_val_str(TXT_KEY_UMP_ENDPOINT_NAME),
        Some("MIDI Workbench")
    );
    assert_eq!(
        info.get_property_val_str(TXT_KEY_PRODUCT_INSTANCE_ID),
        Some("173ACEHDI3nVAUiFH")
    );
    assert_eq!(info.get_properties().iter().count(), 2);
}

/// The thread ends when the daemon's events end: the end is recorded as the daemon's stop and the
/// hook is called once for it, after the events were queued.
#[test]
fn the_thread_records_the_daemons_end_and_calls_the_hook() {
    let (shared, calls) = shared(4);
    let shared = Arc::new(shared);
    let mut events = vec![removed("Keys")].into_iter();
    let thread = spawn_pump(move || events.next(), Arc::clone(&shared)).unwrap();
    thread.join().unwrap();
    assert!(matches!(
        shared.state.lock().failed,
        Some(Error::Mdns(mdns_sd::Error::DaemonShutdown))
    ));
    // One call for the queued event and one for the end.
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(queued_names(&shared), ["Keys._midi2._udp.local."]);
}

/// A panic in the application's hook ends the thread as `Panicked` and nothing unwinds out of it.
#[test]
fn a_panic_of_the_hook_ends_the_thread_as_panicked() {
    let (mut shared, _) = shared(4);
    shared.notify = Some(Notify(Arc::new(|| panic!("the hook panics"))));
    let shared = Arc::new(shared);
    let mut events = vec![removed("Keys")].into_iter();
    let thread = spawn_pump(move || events.next(), Arc::clone(&shared)).unwrap();
    thread.join().expect("the panic does not escape the thread");
    assert!(matches!(shared.state.lock().failed, Some(Error::Panicked)));
}

/// A panic of the daemon's receiver is contained the same way.
#[test]
fn a_panic_of_the_pump_ends_the_thread_as_panicked() {
    let (shared, calls) = shared(4);
    let shared = Arc::new(shared);
    let thread = spawn_pump(|| panic!("the receiver panics"), Arc::clone(&shared)).unwrap();
    thread.join().expect("the panic does not escape the thread");
    assert!(matches!(shared.state.lock().failed, Some(Error::Panicked)));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

/// A drop from inside the thread's own hook does not join the thread it runs on; from another
/// thread the join waits for the end.
#[test]
fn joining_skips_the_thread_it_runs_on_and_waits_for_any_other() {
    let ran = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&ran);
    join_unless_current(std::thread::spawn(move || {
        counted.store(1, Ordering::Relaxed);
    }));
    assert_eq!(
        ran.load(Ordering::Relaxed),
        1,
        "the join waited for the other thread"
    );

    let slot = Arc::new(std::sync::Mutex::new(None));
    let inner = Arc::clone(&slot);
    let (done, finished) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        // The handle is not there yet when the thread starts: wait for it by yielding.
        let handle = loop {
            if let Some(handle) = inner.lock().unwrap().take() {
                break handle;
            }
            std::thread::yield_now();
        };
        join_unless_current(handle);
        done.send(()).unwrap();
    });
    // Put the thread's own handle in the slot: it joins itself, which returns at once.
    *slot.lock().unwrap() = Some(thread);
    finished
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the thread did not join itself");
}

/// What `Drop` does once the daemon stops, on a constructed receiver: the thread blocked in its
/// read ends when the sender goes, and the join returns after the end was recorded.
#[test]
fn the_join_waits_for_a_thread_blocked_in_its_read_until_the_daemon_stops() {
    let (daemon, events) = std::sync::mpsc::channel::<ServiceEvent>();
    let (shared, _) = shared(4);
    let shared = Arc::new(shared);
    let thread = spawn_pump(move || events.recv().ok(), Arc::clone(&shared)).unwrap();
    daemon.send(removed("Keys")).unwrap();
    drop(daemon);
    join_unless_current(thread);
    assert!(matches!(
        shared.state.lock().failed,
        Some(Error::Mdns(mdns_sd::Error::DaemonShutdown))
    ));
    assert_eq!(queued_names(&shared), ["Keys._midi2._udp.local."]);
}

/// An advertisement over a daemon on a port of its own, so nothing of it reaches mDNS, and a second
/// handle of that daemon.
fn advertised() -> (Advertisement, ServiceDaemon) {
    let daemon = ServiceDaemon::new_with_port(45353).expect("a daemon starts");
    let address: IpAddr = "127.0.0.1".parse().unwrap();
    let info = service_info(&identity("Keys", "DEV-1"), "keys", &[address], 5004).unwrap();
    let fullname = info.get_fullname().to_owned();
    daemon.register(info).unwrap();
    let probe = daemon.clone();
    (Advertisement { daemon, fullname }, probe)
}

/// Whether the daemon has stopped, read without waiting: a stopped daemon answers at once.
fn has_stopped(daemon: &ServiceDaemon) -> bool {
    daemon
        .status()
        .is_ok_and(|status| matches!(status.try_recv(), Ok(DaemonStatus::Shutdown)))
}

/// The goodbye (RFC 6762 section 10.1) is sent by the daemon as it stops, so the drop returns only
/// once it has stopped.
#[test]
fn a_dropped_advertisement_has_stopped_its_daemon_when_the_drop_returns() {
    for _ in 0..8 {
        let (advertisement, daemon) = advertised();
        drop(advertisement);
        assert!(has_stopped(&daemon));
    }
}

/// A daemon whose command queue is full refuses the command to stop: the drop asks again.
#[test]
fn a_dropped_advertisement_stops_a_daemon_whose_command_queue_is_full() {
    for _ in 0..8 {
        let (advertisement, daemon) = advertised();
        let (full, done) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let others: Vec<_> = (0..4)
            .map(|_| {
                let daemon = daemon.clone();
                let (full, done) = (Arc::clone(&full), Arc::clone(&done));
                std::thread::spawn(move || {
                    while !done.load(Ordering::Relaxed) {
                        if matches!(daemon.status(), Err(mdns_sd::Error::Again)) {
                            full.store(true, Ordering::Relaxed);
                        }
                    }
                })
            })
            .collect();
        let guard = Instant::now() + Duration::from_secs(30);
        while !full.load(Ordering::Relaxed) {
            assert!(Instant::now() < guard, "the queue fills");
            std::thread::yield_now();
        }
        drop(advertisement);
        let stopped = has_stopped(&daemon);
        done.store(true, Ordering::Relaxed);
        for other in others {
            other.join().unwrap();
        }
        assert!(stopped);
    }
}
