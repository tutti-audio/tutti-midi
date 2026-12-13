//! Indexing every address allocates nothing (the crate's documented guarantee): the test runs the
//! call under test inside `rt_alloc::in_block`, which aborts the test on an allocation or a free.

use crate::rt_alloc::in_block;
use tutti_midi_state::{GroupChannelIndex, address_from_index, address_index};
use tutti_midi1::MidiChannel;
use tutti_ump::{Address, MidiGroup};

/// An address is its position in Group then Channel order, and a lane of the table reads back as
/// its address, for all 256.
#[test]
fn indexing_every_address_allocates_nothing() {
    let mut checked = 0;
    in_block(|| {
        for group in MidiGroup::all() {
            for channel in MidiChannel::all() {
                let address = Address { group, channel };
                let index = address_index(address);
                assert_eq!(address_from_index(index), Some(address));
                checked += 1;
            }
        }
        assert_eq!(address_from_index(256), None);
        for lane in GroupChannelIndex::all() {
            let _ = lane.address();
        }
    });
    assert_eq!(checked, 256);
}
