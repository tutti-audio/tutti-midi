//! [`slope`]: the least-squares line through arrival times.

use tutti_units::Seconds;

/// The slope of the least-squares line through `points`, a time `y` against a time `x`:
/// `sum((x - mean x)(y - mean y)) / sum((x - mean x)^2)`, host seconds per sender second, a plain
/// ratio.
///
/// `None` for fewer than two points and for points with one `x` (no line has a slope there).
pub(super) fn slope(points: impl Iterator<Item = (Seconds, Seconds)> + Clone) -> Option<f64> {
    let (n, sum_x, sum_y) = points.clone().fold((0.0, 0.0, 0.0), |(n, sx, sy), (x, y)| {
        (n + 1.0, sx + x.get(), sy + y.get())
    });
    if n < 2.0 {
        return None;
    }
    let (mean_x, mean_y) = (sum_x / n, sum_y / n);
    let (cross, spread) = points.fold((0.0, 0.0), |(c, s), (x, y)| {
        let dx = x.get() - mean_x;
        (c + dx * (y.get() - mean_y), s + dx * dx)
    });
    (spread > 0.0).then(|| cross / spread)
}

#[cfg(test)]
mod tests {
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
}
