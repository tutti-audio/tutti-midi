use super::*;

/// Failures only end a reader when they come in a row.
#[test]
fn scattered_failures_do_not_end_a_reader_but_consecutive_ones_do() {
    let mut failures = ReadFailures::default();
    for _ in 0..100 {
        assert!(!failures.record_failure());
        failures.record_success();
    }
    for _ in 0..MAX_READ_FAILURES - 1 {
        assert!(!failures.record_failure());
    }
    assert!(
        failures.record_failure(),
        "the {MAX_READ_FAILURES}th in a row ends it"
    );
}
