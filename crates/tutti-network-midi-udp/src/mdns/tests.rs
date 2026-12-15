use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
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
    let shared = Shared {
        queue: Mutex::new(Queue {
            hosts: VecDeque::new(),
            capacity,
            lost: Losses::ZERO,
            failed: None,
            closing: false,
        }),
        notify: Some(Notify(Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        }))),
    };
    (shared, calls)
}

/// What a pump leaves queued, as the full names of the removed Hosts.
fn queued_names(shared: &Shared) -> Vec<String> {
    shared
        .queue
        .lock()
        .hosts
        .iter()
        .map(|event| match event {
            HostEvent::Removed { fullname } => fullname.clone(),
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
    assert_eq!(shared.queue.lock().lost, Losses::lost(2));
}

/// The thread's end is recorded and announced, unless the browser is being dropped.
#[test]
fn the_end_of_the_thread_is_recorded_unless_the_browser_is_closing() {
    let (shared, _) = shared(1);
    assert!(shared.end(Error::Panicked));
    assert!(matches!(shared.queue.lock().failed, Some(Error::Panicked)));
    let (closing, _) = self::shared(1);
    closing.queue.lock().closing = true;
    assert!(!closing.end(Error::Panicked));
    assert!(closing.queue.lock().failed.is_none());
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
fn the_srv_record_holds_the_port_the_host_listens_on() {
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
