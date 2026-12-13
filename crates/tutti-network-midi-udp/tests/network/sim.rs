//! What the tests here share.

use tutti_network_midi::EndpointIdentity;
use tutti_ump::Ump;
use tutti_ump::stream::{EndpointName, ProductInstanceId};

pub(crate) fn identity(name: &str, id: &str) -> EndpointIdentity {
    EndpointIdentity::new(
        EndpointName::new(name).unwrap(),
        ProductInstanceId::new(id).unwrap(),
    )
    .unwrap()
}

pub(crate) fn note_on(note: u8) -> Ump {
    Ump::masked([0x4090_0000 | (u32::from(note) << 8), 0x8000_0000, 0, 0])
}
