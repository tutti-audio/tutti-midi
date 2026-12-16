//! What the tests here share: identities and notes.

use tutti_network_midi::EndpointIdentity;
use tutti_ump::Ump;
use tutti_ump::midi1::MidiChannel;

pub(crate) fn identity(name: &str, id: &str) -> EndpointIdentity {
    EndpointIdentity::new(name, id).unwrap()
}

/// A MIDI 2.0 Note On at full velocity on the first channel of the first Group.
pub(crate) fn note_on(note: u8) -> Ump {
    tutti_midi_testing::note_on(MidiChannel::new(0).unwrap(), note, 0xFFFF)
}
