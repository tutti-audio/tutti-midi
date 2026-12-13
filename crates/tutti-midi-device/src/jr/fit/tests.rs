use super::*;

const fn s(seconds: f64) -> Seconds {
    Seconds::new(seconds)
}

/// Arrivals every 2 ms at senders' seconds 0, 1, 2, 3 give a slope of 0.002.
#[test]
fn points_on_a_line_give_its_slope() {
    let points = (0..4).map(|i| (s(f64::from(i)), s(0.002 * f64::from(i))));
    assert!((slope(points).unwrap() - 0.002).abs() < 1e-15);
}

/// The fit is a least-squares one: noise either side of a line leaves its slope.
#[test]
fn points_scattered_evenly_about_a_line_keep_its_slope() {
    let points = [
        (s(0.0), s(0.001)),
        (s(1.0), s(1.0)),
        (s(2.0), s(2.001)),
        (s(3.0), s(3.0)),
    ];
    assert!((slope(points.into_iter()).unwrap() - 1.0).abs() < 1e-3);
}

/// One point, or every point at one `x`, has no slope.
#[test]
fn fewer_than_two_points_or_one_x_have_no_slope() {
    assert_eq!(slope([(s(1.0), s(0.5))].into_iter()), None);
    assert_eq!(
        slope([(s(1.0), s(0.5)), (s(1.0), s(0.7))].into_iter()),
        None
    );
}
