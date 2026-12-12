//! Publishing a Host over mDNS.

use tutti_midi_network::InstanceNameError;
use tutti_midi_network_udp::{Advertisement, MdnsError};

use crate::sim::identity;

#[test]
fn advertising_an_identity_whose_instance_name_passes_63_octets_is_refused_before_any_daemon_starts()
 {
    // The id (42 octets at most), a dash and the name: 42 + 1 + 21 = 64 octets is one past the label.
    let id = "i".repeat(42);
    assert!(matches!(
        Advertisement::start(&identity(&"n".repeat(21), &id), "host", &[], 5004),
        Err(MdnsError::InstanceName(InstanceNameError { octets: 64 }))
    ));
}
