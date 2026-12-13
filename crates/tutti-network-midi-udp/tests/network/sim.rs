//! What the tests here share.

use tutti_network_midi::EndpointIdentity;
use tutti_ump::Ump;

pub(crate) fn identity(name: &str, id: &str) -> EndpointIdentity {
    EndpointIdentity::new(name, id).unwrap()
}

pub(crate) fn note_on(note: u8) -> Ump {
    Ump::masked([0x4090_0000 | (u32::from(note) << 8), 0x8000_0000, 0, 0])
}
