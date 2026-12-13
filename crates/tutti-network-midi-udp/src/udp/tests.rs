use super::*;

#[test]
fn a_wait_equal_to_the_one_the_socket_holds_is_not_set_again() {
    let mut timeout = ReadTimeout::default();
    let wait = Duration::from_millis(100);
    assert!(timeout.needs(wait), "a fresh socket holds none");
    assert!(!timeout.needs(wait));
    assert!(!timeout.needs(wait));
}

#[test]
fn a_changed_wait_is_set_and_then_held() {
    let mut timeout = ReadTimeout::default();
    assert!(timeout.needs(Duration::from_millis(100)));
    assert!(timeout.needs(Duration::from_millis(7)));
    assert!(!timeout.needs(Duration::from_millis(7)));
    assert!(
        timeout.needs(Duration::from_millis(100)),
        "going back is a change"
    );
}

#[test]
fn a_wait_whose_set_failed_is_set_again() {
    let mut timeout = ReadTimeout::default();
    let wait = Duration::from_millis(100);
    assert!(timeout.needs(wait));
    timeout.forget();
    assert!(timeout.needs(wait));
}

mod roles;
