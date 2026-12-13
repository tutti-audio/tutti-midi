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
mod tests;
