use super::*;

/// Every one of the 256 addresses, sorted by Group then Channel, sits at its own position
/// (the Group's index times sixteen plus the Channel's), and the position reads back as the
/// address.
#[test]
fn an_address_is_its_position_in_group_then_channel_order() {
    let all: Vec<Address> = MidiGroup::all()
        .flat_map(|group| MidiChannel::all().map(move |channel| Address { group, channel }))
        .collect();
    assert_eq!(all.len(), 256);
    assert!(all.iter().enumerate().all(|(i, a)| address_index(*a) == i));
    assert!(
        all.iter()
            .all(|a| address_of_lane(address_index(*a) as u8) == *a)
    );
    assert!(
        all.iter()
            .enumerate()
            .all(|(i, a)| (a.group.index(), a.channel.index()) == (i / 16, i % 16))
    );
}

/// Group 2, Channel 5 is position 37.
#[test]
fn group_2_channel_5_is_position_37() {
    let address = Address {
        group: MidiGroup::new(2).unwrap(),
        channel: MidiChannel::new(5).unwrap(),
    };
    assert_eq!(address_index(address), 37);
}
