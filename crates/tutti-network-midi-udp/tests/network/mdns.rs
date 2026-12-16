//! Publishing a Host over mDNS.

use mdns_sd::{ResolvedService, ServiceInfo, TxtProperty};
use tutti_network_midi::discovery;
use tutti_network_midi::discovery::{
    SERVICE_TYPE, TXT_KEY_PRODUCT_INSTANCE_ID, TXT_KEY_UMP_ENDPOINT_NAME,
};
use tutti_network_midi_udp::Error;
use tutti_network_midi_udp::mdns::{Advertisement, FoundHost};
use tutti_ump::unicode::BoundedTextError;

use crate::fixtures::identity;

#[test]
fn advertising_an_identity_whose_instance_name_passes_63_octets_is_refused_before_any_daemon_starts()
 {
    // The id (42 octets at most), a dash and the name: 42 + 1 + 21 = 64 octets is one past the label.
    let id = "i".repeat(42);
    assert!(matches!(
        Advertisement::new(&identity(&"n".repeat(21), &id), "host", &[], 5004),
        Err(Error::ServiceInstanceName(BoundedTextError::TooLong {
            max: 63
        }))
    ));
}

/// A resolved service of the Host type with `properties` and `addresses`, as the daemon reports
/// one.
fn resolved(addresses: &[&str], properties: Vec<TxtProperty>) -> ResolvedService {
    ServiceInfo::new(
        SERVICE_TYPE,
        "DEV-1-Keys",
        "keys.local.",
        addresses,
        5004,
        properties,
    )
    .unwrap()
    .as_resolved_service()
}

/// The discovery error a refused service carries.
fn discovery_cause(refused: Result<FoundHost, Error>) -> std::sync::Arc<discovery::Error> {
    match refused {
        Err(Error::Discovery(cause)) => cause,
        other => panic!("not a discovery error: {other:?}"),
    }
}

fn txt(key: &str, value: &[u8]) -> TxtProperty {
    TxtProperty::from((key, value))
}

/// Spec: m2-124/4.4#1
#[test]
fn a_resolved_service_is_a_host_with_its_identity_and_sorted_addresses() {
    let service = resolved(
        &["192.0.2.9", "192.0.2.7"],
        vec![
            txt(TXT_KEY_UMP_ENDPOINT_NAME, b"Keys"),
            txt(TXT_KEY_PRODUCT_INSTANCE_ID, b"DEV-1"),
        ],
    );
    let host = FoundHost::try_from(&service).unwrap();
    assert_eq!(host.identity, identity("Keys", "DEV-1"));
    assert_eq!(
        host.addresses,
        vec![
            "192.0.2.7:5004".parse().unwrap(),
            "192.0.2.9:5004".parse().unwrap()
        ]
    );
}

/// Spec: m2-124/4.4#1
#[test]
fn a_service_without_a_required_txt_key_is_refused_naming_the_key() {
    let service = resolved(
        &["192.0.2.7"],
        vec![txt(TXT_KEY_PRODUCT_INSTANCE_ID, b"DEV-1")],
    );
    assert!(matches!(
        *discovery_cause(FoundHost::try_from(&service)),
        discovery::Error::MissingKey(TXT_KEY_UMP_ENDPOINT_NAME)
    ));
}

/// Spec: m2-124/4.4#1
#[test]
fn a_txt_value_that_is_not_utf8_is_refused_naming_the_key() {
    let service = resolved(
        &["192.0.2.7"],
        vec![
            txt(TXT_KEY_UMP_ENDPOINT_NAME, &[0xFF, 0xFE]),
            txt(TXT_KEY_PRODUCT_INSTANCE_ID, b"DEV-1"),
        ],
    );
    assert!(matches!(
        *discovery_cause(FoundHost::try_from(&service)),
        discovery::Error::NotUtf8 {
            key: TXT_KEY_UMP_ENDPOINT_NAME,
            ..
        }
    ));
}

/// Spec: m2-124/4.4#1
#[test]
fn txt_values_that_are_no_identity_are_refused_with_the_discovery_error() {
    let service = resolved(
        &["192.0.2.7"],
        vec![
            txt(TXT_KEY_UMP_ENDPOINT_NAME, b""),
            txt(TXT_KEY_PRODUCT_INSTANCE_ID, b"DEV-1"),
        ],
    );
    assert!(matches!(
        *discovery_cause(FoundHost::try_from(&service)),
        discovery::Error::Empty(TXT_KEY_UMP_ENDPOINT_NAME)
    ));
}

#[test]
fn a_service_with_no_address_is_no_host() {
    let service = resolved(
        &[],
        vec![
            txt(TXT_KEY_UMP_ENDPOINT_NAME, b"Keys"),
            txt(TXT_KEY_PRODUCT_INSTANCE_ID, b"DEV-1"),
        ],
    );
    assert!(matches!(
        FoundHost::try_from(&service),
        Err(Error::NoAddress)
    ));
}

/// A link-local IPv6 address keeps the scope id of the interface it was found on, and a global one
/// has none: an address sent to without it goes nowhere.
#[test]
fn an_ipv6_link_local_address_keeps_its_scope_id() {
    use mdns_sd::ScopedIp;
    use std::net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6};

    let on_interface = |ip: Ipv6Addr, index: u32| {
        ScopedIp::from(&if_addrs::Interface {
            name: "eth0".to_owned(),
            addr: if_addrs::IfAddr::V6(if_addrs::Ifv6Addr {
                ip,
                netmask: Ipv6Addr::UNSPECIFIED,
                prefixlen: 64,
                broadcast: None,
            }),
            index: Some(index),
            oper_status: if_addrs::IfOperStatus::Up,
            is_p2p: false,
            #[cfg(windows)]
            adapter_name: String::new(),
        })
    };
    let link_local = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
    let global = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1);
    let mut service = resolved(
        &[],
        vec![
            txt(TXT_KEY_UMP_ENDPOINT_NAME, b"Keys"),
            txt(TXT_KEY_PRODUCT_INSTANCE_ID, b"DEV-1"),
        ],
    );
    service.addresses.insert(on_interface(link_local, 3));
    service.addresses.insert(on_interface(global, 3));
    let host = FoundHost::try_from(&service).unwrap();
    assert!(
        host.addresses
            .contains(&SocketAddr::V6(SocketAddrV6::new(link_local, 5004, 0, 3)))
    );
    assert!(
        host.addresses
            .contains(&SocketAddr::new(IpAddr::V6(global), 5004))
    );
    assert_eq!(host.addresses.len(), 2);
}
