//! Moving times between clocks.

/// `ticks` of a clock with `from` ticks a second, in ticks of one with `to`, rounded to the
/// nearest, halves away from zero.
pub(crate) fn rescale(ticks: i64, from: u32, to: u32) -> i64 {
    let (from, to) = (i128::from(from.max(1)), i128::from(to));
    let scaled = i128::from(ticks) * to;
    let half = from / 2;
    let rounded = if scaled >= 0 {
        (scaled + half) / from
    } else {
        (scaled - half) / from
    };
    i64::try_from(rounded).unwrap_or(if rounded < 0 { i64::MIN } else { i64::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_to_the_nearest_tick() {
        assert_eq!(rescale(167, 1000, 90_000), 15_030);
        assert_eq!(rescale(-21, 1000, 48_000), -1008);
        assert_eq!(rescale(1, 3, 2), 1);
        assert_eq!(rescale(-1, 3, 2), -1);
        assert_eq!(rescale(1, 4, 2), 1);
        assert_eq!(rescale(i64::MAX, 1, 1_000_000), i64::MAX);
    }
}
