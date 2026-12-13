use super::*;
use tutti_ump::{Address, MidiChannel, Voice1, U7, Message};

/// **A union holds what either held, once each**, and `pop` takes the
/// lowest first.
#[test]
fn a_union_holds_each_controller_once_and_pop_takes_the_first() {
    let address = Address::from(MidiChannel::new(0).unwrap());
    let down = |cc: u8| {
        Ump::from(Message::midi1(
            address,
            Voice1::control_change(ControllerNumber::new(cc).unwrap(), U7::new(127).unwrap()),
        ))
    };
    let (mut a, mut b) = (HeldControllers::new(), HeldControllers::new());
    a.observe(down(66));
    b.observe(down(66));
    b.observe(down(64));
    a.union_with(&b);
    assert_eq!(a.releases().count(), 2);
    let first = a.pop().unwrap();
    assert_eq!(first, Ump([0x2000_0000 | 0x00b0_4000, 0, 0, 0]));
    assert_eq!(a.releases().count(), 1);
    a.clear();
    assert_eq!(a.pop(), None);
}
