//! An address's table index.

use tutti_midi_state::{address_from_index, address_index};
use tutti_midi1::MidiChannel;
use tutti_ump::{Address, MidiGroup};

/// Every one of the 256 addresses, sorted by Group then Channel, sits at its own position, and
/// the position reads back as the address; 256 is no position.
#[test]
fn an_address_is_its_position_in_group_then_channel_order() {
    let all: Vec<Address> = MidiGroup::all()
        .flat_map(|group| MidiChannel::all().map(move |channel| Address { group, channel }))
        .collect();
    assert_eq!(all.len(), 256);
    assert!(all.iter().enumerate().all(|(i, a)| address_index(*a) == i));
    assert!(
        all.iter()
            .all(|a| address_from_index(address_index(*a)) == Some(*a))
    );
    assert_eq!(address_from_index(256), None);
    assert_eq!(address_from_index(usize::MAX), None);
}
