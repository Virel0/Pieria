//! Prediction residuals (RFC 9639, 9.2.5): each sample less what a fixed predictor makes of
//! the samples before it. They're worked out exactly, in 64 bits or in 32 where they're known to
//! fit; a residual that doesn't fit what a subframe may hold makes the predictor unusable for
//! that subframe.

/// Whether `e` is a residual a subframe may hold: within 32 bits, and above −2^31 so that its
/// folded Rice value and its size fit 32 bits too.
#[inline(always)]
fn fits(e: i64) -> bool {
    e > i64::from(i32::MIN) && e <= i64::from(i32::MAX)
}

/// For the fixed predictors of order 0 to 4, the sum of their residuals' sizes over the samples
/// of `x`, of `depth` bits, from `start` on, which must be at least 4: an estimate of how well
/// each predicts.
pub(crate) fn fixed_sums(x: &[i32], start: usize, depth: u32) -> [u64; 5] {
    if start < 4 {
        return [u64::MAX; 5];
    }
    // Order 4's residuals are at most 16 times the largest sample, so up to 27 bits they fit
    // 32 bits, and vector units take twice as many at once.
    if depth <= 27 {
        fixed_sums_in::<i32>(x, start)
    } else {
        fixed_sums_in::<i64>(x, start)
    }
}

/// [`fixed_sums`] worked out in `T`.
#[inline(always)]
fn fixed_sums_in<T>(x: &[i32], start: usize) -> [u64; 5]
where
    T: From<i32> + Copy + std::ops::Sub<Output = T> + std::ops::Add<Output = T> + Size,
{
    let n = x.len();
    let at = |back: usize| {
        x.get(start.saturating_sub(back)..n.saturating_sub(back))
            .unwrap_or_default()
    };
    let mut sums = [0u64; 5];
    let rows = at(0).iter().zip(at(1)).zip(at(2)).zip(at(3)).zip(at(4));
    for ((((&a, &b), &c), &d), &e) in rows {
        let (a, b, c, d, e) = (T::from(a), T::from(b), T::from(c), T::from(d), T::from(e));
        // Each order's residual is the one before's, less the same for the sample before.
        let (d1, d2, d3) = (b - c, c - d, d - e);
        let e1 = a - b;
        let e2 = e1 - d1;
        let e3 = e2 - (d1 - d2);
        let e4 = e3 - (d1 - d2 - (d2 - d3));
        for (sum, v) in sums.iter_mut().zip([a, e1, e2, e3, e4]) {
            *sum += v.size();
        }
    }
    sums
}

/// A number's size, as a `u64`.
trait Size {
    fn size(self) -> u64;
}

impl Size for i32 {
    #[inline(always)]
    fn size(self) -> u64 {
        u64::from(self.unsigned_abs())
    }
}

impl Size for i64 {
    #[inline(always)]
    fn size(self) -> u64 {
        self.unsigned_abs()
    }
}

/// The residuals of the fixed predictor of `order`, 0 to 4, into `out` from index `order` on,
/// `out` as long as `x`; false if one doesn't fit a subframe.
pub(crate) fn fixed(x: &[i32], order: usize, out: &mut [i32]) -> bool {
    let n = x.len();
    let at = |back: usize| x.get(order - back..n - back).unwrap_or_default();
    let to = out.get_mut(order..n).unwrap_or_default();
    let mut ok = true;
    let mut put = |slot: &mut i32, e: i64| {
        ok &= fits(e);
        *slot = e as i32;
    };
    let w = |v: i32| i64::from(v);
    match order {
        0 => to.iter_mut().zip(at(0)).for_each(|(o, &a)| put(o, w(a))),
        1 => to
            .iter_mut()
            .zip(at(0).iter().zip(at(1)))
            .for_each(|(o, (&a, &b))| put(o, w(a) - w(b))),
        2 => to
            .iter_mut()
            .zip(at(0).iter().zip(at(1)).zip(at(2)))
            .for_each(|(o, ((&a, &b), &c))| put(o, w(a) - 2 * w(b) + w(c))),
        3 => to
            .iter_mut()
            .zip(at(0).iter().zip(at(1)).zip(at(2)).zip(at(3)))
            .for_each(|(o, (((&a, &b), &c), &d))| {
                put(o, w(a) - 3 * w(b) + 3 * w(c) - w(d));
            }),
        _ => to
            .iter_mut()
            .zip(at(0).iter().zip(at(1)).zip(at(2)).zip(at(3)).zip(at(4)))
            .for_each(|(o, ((((&a, &b), &c), &d), &e))| {
                put(o, w(a) - 4 * w(b) + 6 * w(c) - 4 * w(d) + w(e));
            }),
    }
    ok
}

#[cfg(test)]
mod tests;
