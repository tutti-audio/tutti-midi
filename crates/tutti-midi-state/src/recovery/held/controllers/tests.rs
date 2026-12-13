use super::*;
use tutti_ump::{Address, Message};
use tutti_midi1::{MidiChannel, U7, channel_voice};

/// **A union holds what either held, once each**, and a release hands
/// out the lowest first.
#[test]
fn a_union_holds_each_controller_once_and_release_takes_the_lowest_first() {
    let address = Address::from(MidiChannel::new(0).unwrap());
    let down = |cc: u8| {
        Ump::from(Message::midi1(
            address,
            channel_voice::ChannelVoice::control_change(ControllerNumber::new(cc).unwrap(), U7::new(127).unwrap()),
        ))
    };
    let (mut a, mut b) = (HeldControllers::new(), HeldControllers::new());
    a.observe(down(66));
    b.observe(down(66));
    b.observe(down(64));
    a.union_with(&b);
    assert_eq!(a.releases().count(), 2);
    let mut first = None;
    a.release(None, |ump| first.replace(ump).is_none()).unwrap_err();
    assert_eq!(first, Some(Ump::masked([0x2000_0000 | 0x00b0_4000, 0, 0, 0])));
    assert_eq!(a.releases().count(), 1);
    a.clear();
    a.release(None, |_| unreachable!("nothing is held")).unwrap();
}
