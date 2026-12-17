use super::*;

/// The port closes when the last handle on it lets go, and not before.
#[test]
fn a_port_closes_with_its_last_handle() {
    let mut ports = OpenPorts::<u8>::default();
    ports.opened("a");
    ports.opened("a");
    assert!(!ports.released("a"));
    assert!(ports.released("a"));
}

/// Two ports are counted apart.
#[test]
fn ports_are_counted_apart() {
    let mut ports = OpenPorts::<u8>::default();
    ports.opened("a");
    ports.opened("b");
    assert!(ports.released("a"));
    assert!(ports.released("b"));
}

/// A port opened again after it closed starts a new count, and a handle that was never noted closes
/// nothing.
#[test]
fn a_port_opened_again_counts_afresh_and_an_unknown_one_closes_nothing() {
    let mut ports = OpenPorts::<u8>::default();
    assert!(!ports.released("a"));
    ports.opened("a");
    assert!(ports.released("a"));
    assert!(!ports.released("a"));
    ports.opened("a");
    assert!(ports.released("a"));
}

/// A port that was closed is closing until its close settles, whoever is opened on it meanwhile: every
/// handle opened in between is told what to wait for, not only the first. (An earlier form forgot the
/// close at the first open, and the second handle opened its port ahead of the close.)
#[test]
fn a_closing_port_tells_every_opener_what_to_wait_for_until_the_close_ends() {
    let mut ports = OpenPorts::<u8>::default();
    ports.opened("a");
    assert!(ports.released("a"));
    let close = ports.closing("a", 7);
    assert_eq!(ports.closed_when("a"), Some(7));
    assert_eq!(ports.closed_when("b"), None);
    ports.opened("a");
    assert_eq!(
        ports.closed_when("a"),
        Some(7),
        "the second opener waits too"
    );
    ports.opened("a");
    assert_eq!(ports.closed_when("a"), Some(7), "and the third");
    ports.finished("a", close);
    assert_eq!(ports.closed_when("a"), None);
}

/// A close that a later close replaced does not clear the later one when it settles.
#[test]
fn a_finished_close_leaves_the_later_close_of_the_port() {
    let mut ports = OpenPorts::<u8>::default();
    let first = ports.closing("a", 1);
    let second = ports.closing("a", 2);
    assert_ne!(first, second);
    assert_eq!(ports.closed_when("a"), Some(2));
    ports.finished("a", first);
    assert_eq!(ports.closed_when("a"), Some(2));
    ports.finished("a", second);
    assert_eq!(ports.closed_when("a"), None);
}

/// The count of a port is how many handles are open on it.
#[test]
fn the_count_is_the_handles_open() {
    let mut ports = OpenPorts::<u8>::default();
    assert_eq!(ports.count("a"), 0);
    ports.opened("a");
    ports.opened("a");
    assert_eq!(ports.count("a"), 2);
    assert!(!ports.released("a"));
    assert_eq!(ports.count("a"), 1);
    assert!(ports.released("a"));
    assert_eq!(ports.count("a"), 0);
}
