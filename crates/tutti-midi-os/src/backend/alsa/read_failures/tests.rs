use super::*;

/// Failures only end a reader when they come in a row.
#[test]
fn scattered_failures_do_not_end_a_reader_but_a_run_of_them_does() {
    let mut failures = ReadFailures::default();
    for _ in 0..100 {
        assert!(!failures.failed());
        failures.read();
    }
    for _ in 0..MAX_READ_FAILURES - 1 {
        assert!(!failures.failed());
    }
    assert!(
        failures.failed(),
        "the {MAX_READ_FAILURES}th in a row ends it"
    );
}
