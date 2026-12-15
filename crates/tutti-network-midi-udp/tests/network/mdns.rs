//! Publishing a Host over mDNS.

use mdns_sd::{ResolvedService, ServiceInfo, TxtProperty};
use tutti_network_midi::discovery;
use tutti_network_midi::discovery::{
    SERVICE_TYPE, TXT_KEY_PRODUCT_INSTANCE_ID, TXT_KEY_UMP_ENDPOINT_NAME,
};
use tutti_network_midi_udp::Error;
use tutti_network_midi_udp::mdns::{Advertisement, FoundHost};
use tutti_ump::unicode::BoundedTextError;

use crate::sim::identity;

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
    let host = FoundHost::from_service(&service).unwrap();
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
        *discovery_cause(FoundHost::from_service(&service)),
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
        *discovery_cause(FoundHost::from_service(&service)),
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
        *discovery_cause(FoundHost::from_service(&service)),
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
        FoundHost::from_service(&service),
        Err(Error::NoAddress)
    ));
}
