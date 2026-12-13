use super::*;
use futures_lite::StreamExt;
use tutti_network_midi::discovery::{TXT_KEY_PRODUCT_INSTANCE_ID, TXT_KEY_UMP_ENDPOINT_NAME};

fn browsing(events: Vec<ServiceEvent>) -> impl Stream<Item = HostEvent> {
    futures_lite::stream::poll_fn({
        let mut events = futures_lite::stream::iter(events);
        move |cx| poll_hosts(&mut events, cx)
    })
}

/// Events that name no Host are skipped, and once the daemon's events have
/// ended the stream answers `None` every time after.
#[test]
fn a_browse_skips_events_naming_no_host_and_ends_with_none_for_good() {
    let mut hosts = Box::pin(browsing(vec![
        ServiceEvent::SearchStarted(SERVICE_TYPE.to_owned()),
        ServiceEvent::ServiceRemoved(
            SERVICE_TYPE.to_owned(),
            "Keys._midi2._udp.local.".to_owned(),
        ),
    ]));
    let first = futures_lite::future::block_on(hosts.next());
    assert!(
        matches!(first, Some(HostEvent::Removed { fullname }) if fullname == "Keys._midi2._udp.local.")
    );
    assert!(futures_lite::future::block_on(hosts.next()).is_none());
    assert!(futures_lite::future::block_on(hosts.next()).is_none());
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
        Err(MdnsError::Hostname(_))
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
