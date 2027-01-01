//! The sum of absolute differences from which a vector can no longer beat the best so far,
//! so that its sum need not be finished ([`crate::inter::Reference::sad_until`]).

/// The least sum whose cost, the sum plus `bits` as the search adds them, is `under` or
/// more: a vector whose sum reaches it does not cost less than `under`, and neither does
/// one whose first rows' sum does, as a cost never falls when its sum grows. With nothing
/// to beat yet, or a bound past any block's sum, no sum reaches it.
pub(crate) fn losing(under: f64, bits: f64) -> u64 {
    let edge = under - bits;
    // Not a number, or more than 64 × 64 samples of 16 bits could differ by.
    if edge.is_nan() || edge >= 1e12 {
        return u64::MAX;
    }
    // The edge rounded up, which for a processor without an instruction for it is a call.
    let whole = edge.max(0.0) as i64;
    let mut sum = whole.unsigned_abs() + u64::from((whole as f64) < edge);
    // The addition's rounding may put the edge a sum or two either side of that.
    while sum > 0 && (sum - 1) as f64 + bits >= under {
        sum -= 1;
    }
    while (sum as f64) + bits < under {
        sum += 1;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::losing;

    #[test]
    fn a_sum_loses_exactly_from_the_bound_on() {
        let mut x = 7u64;
        let mut next = || {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            x >> 33
        };
        for _ in 0..20_000 {
            // Costs as the search makes them: a sum and bits times a rate, or whole numbers.
            let bits = (next() % 4000) as f64 * 0.37 / ((next() % 7) as f64 + 1.0);
            let bits = if next() % 5 == 0 { bits.floor() } else { bits };
            let best = (next() % 300_000) as f64 + (next() % 3000) as f64 * 0.21;
            let under = if next() % 4 == 0 { best.floor() } else { best };
            let bound = losing(under, bits);
            for sum in bound.saturating_sub(3)..bound + 4 {
                let loses = sum as f64 + bits >= under;
                assert_eq!(loses, sum >= bound, "{sum} + {bits} against {under}");
            }
        }
    }

    #[test]
    fn nothing_loses_to_no_best_and_everything_to_a_best_under_its_bits() {
        assert_eq!(losing(f64::MAX, 12.5), u64::MAX);
        assert_eq!(losing(f64::NAN, 1.0), u64::MAX);
        assert_eq!(losing(1e13, 0.0), u64::MAX);
        // A vector whose bits alone cost the best or more loses with any sum.
        assert_eq!(losing(40.0, 40.0), 0);
        assert_eq!(losing(40.0, 90.5), 0);
        assert_eq!(losing(41.0, 40.0), 1);
        assert_eq!(losing(40.5, 40.0), 1);
        assert_eq!(losing(100.0, 0.25), 100);
        assert_eq!(losing(100.25, 0.25), 100);
    }
}
