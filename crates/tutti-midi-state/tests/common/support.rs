//! Packets and addresses the wire tests share.

use tutti_ump::{Address, ControllerNumber, Message, MidiChannel, MidiGroup, U7, Ump, Voice1};

/// The address of `channel` on `group`.
pub(crate) const fn at(group: u8, channel: u8) -> Address {
    Address {
        group: MidiGroup::new(group).unwrap(),
        channel: MidiChannel::new(channel).unwrap(),
    }
}

/// A MIDI 1.0 Control Change on Group 0.
pub(crate) fn cc1(channel: u8, controller: ControllerNumber, value: u8) -> Ump {
    Message::midi1(
        at(0, channel),
        Voice1::control_change(controller, U7::new(value).unwrap()),
    )
    .into()
}
