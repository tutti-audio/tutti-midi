use web_time::Instant;

use super::*;
use tutti_ump::U7;

#[test]
fn the_wait_is_a_range_checked_value() {
    use tutti_test_support::range_contract::{RangeContract, check_range_contract};
    check_range_contract(&RangeContract {
        new: TimeoutWait::new,
        get: TimeoutWait::get,
        valid: &[0, 1, 127],
        invalid: &[128, 255],
    });
}

#[test]
fn only_a_timeout_wait_ack_is_a_wait() {
    let wait = StatusMessage::new(
        U7::new(0x34).unwrap(),
        AckStatus::TimeoutWait(TimeoutWait::new(30).unwrap()),
    );
    assert_eq!(
        TimeoutWait::from_ack(&wait),
        Some(TimeoutWait::new(30).unwrap())
    );
    assert_eq!(
        TimeoutWait::from_ack(&StatusMessage::new(
            U7::new(0x34).unwrap(),
            AckStatus::FlowControlNextChunks
        )),
        None
    );
}

// M2-103 §12.2.1, Example 1: a wait of 0x3C (6 s) is added to the 3 s in hand,
// 9 s in all; a second wait adds again, and a wait of 0 adds nothing.
/// Spec: m2-103/12.2.1#2
#[test]
fn a_wait_is_added_to_the_time_left() {
    let now = Instant::now();
    let mut wait = now.checked_add(Duration::from_secs(3));
    TimeoutWait::new(0x3C).unwrap().extend(&mut wait);
    assert_eq!(wait, Some(now + Duration::from_secs(9)));
    TimeoutWait::new(0x1E).unwrap().extend(&mut wait);
    assert_eq!(wait, Some(now + Duration::from_secs(12)));
    TimeoutWait::new(0).unwrap().extend(&mut wait);
    assert_eq!(wait, Some(now + Duration::from_secs(12)));
}

// A deadline that never passes (`None`) is never up and bounds nothing; one
// that does pass is up at the deadline itself and after (wait.rs).
#[test]
fn a_deadline_is_up_at_itself_and_a_never_deadline_is_not_up() {
    let now = Instant::now();
    let at = now.checked_add(Duration::from_secs(3));
    assert!(!deadline_passed(at, now));
    assert!(deadline_passed(at, now + Duration::from_secs(3)));
    assert!(deadline_passed(at, now + Duration::from_secs(4)));
    assert!(!deadline_passed(None, now + Duration::from_secs(4)));
}

#[test]
fn the_sooner_deadline_wins_and_never_bounds_nothing() {
    let now = Instant::now();
    let (early, late) = (
        now.checked_add(Duration::from_secs(1)),
        now.checked_add(Duration::from_secs(2)),
    );
    assert_eq!(sooner(early, late), early);
    assert_eq!(sooner(late, early), early);
    assert_eq!(sooner(None, late), late);
    assert_eq!(sooner(early, None), early);
    assert_eq!(sooner(None, None), None);
}
