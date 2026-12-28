//! What the `TestSystem` of `testing` says it does.

use tutti_midi_os::PortDirection;
use tutti_midi_os::custom::Listing;
use tutti_midi_os::testing::TestSystem;

#[test]
fn a_replaced_number_ends_what_is_open_on_it_although_the_port_looks_the_same() {
    let system = TestSystem::new();
    let keys = system.plug_in("Keys", PortDirection::Input);
    let client = system.builder().open().unwrap();
    let input = client.open_input(&keys).unwrap();

    system.list(Listing::new(vec![keys.clone()]));
    assert!(!input.is_closed());

    system.list(Listing::new(vec![keys.clone()]).with_replaced([keys.id]));
    assert!(input.is_closed());
    assert_eq!(system.open_input_count(&keys), 0);
    assert_eq!(client.ports(), [keys]);
}
