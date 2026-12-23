use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::Count;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;

use super::*;

/// What Core MIDI reports of an Endpoint is carried as it gave it: it gives no UMP version, so the
/// record has none, and the rest is the Endpoint Info Notification's fields (M2-104 section 7.1.2).
#[test]
fn an_endpoint_has_no_version_where_core_midi_gives_none() {
    let reported = tutti_core_midi::EndpointInfo {
        name: Some("Piano".to_owned()),
        protocol: MaybeReserved::Value(Protocol::Midi2),
        protocols: Some(Protocols::Both),
        static_function_blocks: true,
        number_of_function_blocks: MaybeReserved::Value(Count::new(1).unwrap()),
        rx_jr: true,
        tx_jr: false,
        source_unique_id: None,
        destination_unique_id: None,
        identity: None,
        product_instance_id: None,
        blocks: Vec::new(),
    };
    let info = endpoint_info_of(&reported);
    assert_eq!(info.version, None);
    assert_eq!(info.protocols, Some(Protocols::Both));
    assert!(info.has_static_function_blocks);
    assert_eq!(
        (
            info.can_receive_jr_timestamps,
            info.can_transmit_jr_timestamps
        ),
        (true, false)
    );
    assert_eq!(info.protocol, Some(MaybeReserved::Value(Protocol::Midi2)));
}
