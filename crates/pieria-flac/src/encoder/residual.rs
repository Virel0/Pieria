//! Prediction residuals (RFC 9639, 9.2.5 and 9.2.6): each sample less what a fixed or linear
//! predictor makes of the samples before it. They're worked out exactly, in 64 bits or in 32
//! where they're known to fit; a residual that doesn't fit what a subframe may hold makes the
//! predictor unusable for that subframe.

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

/// The residuals of a linear predictor into `out` from index `order` on, `out` as long as `x`:
/// `coefficients` (newest sample's first, as many as the order, 1 to 32) times the samples
/// before, summed, shifted right by `shift`, and taken from each sample. `peak` is the largest
/// sample's size in `x`. False if a residual doesn't fit a subframe.
///
/// Each order has its own loop, its sum unrolled, so vector units work out several residuals
/// at once. Vector units multiply 32-bit numbers far faster than 64-bit ones, so the sums are
/// done in 32 bits wherever they're known to fit: whole, when the coefficients' sizes added up
/// times the peak fit, as for most 16-bit audio; else split, each sample's low 12 bits and the
/// rest summed apart, as for 24-bit audio. Only what fits neither way is summed in 64 bits.
pub(crate) fn lpc(x: &[i32], coefficients: &[i32], shift: u32, peak: u32, out: &mut [i32]) -> bool {
    let order = coefficients.len();
    if order == 0 || order >= x.len() {
        return false;
    }
    let sizes: u64 = coefficients
        .iter()
        .map(|c| u64::from(c.unsigned_abs()))
        .sum();
    let fit = |most: u64| sizes * most < 1 << 31;
    let mode = if fit(u64::from(peak)) {
        WHOLE
    } else if fit(LOW as u64) && fit(u64::from(peak >> SPLIT) + 1) {
        SPLIT_SUMS
    } else {
        WIDE
    };
    // Oldest sample's coefficient first, to match the samples in each window.
    let mut oldest = [0i32; 32];
    for (to, &c) in oldest.iter_mut().zip(coefficients.iter().rev()) {
        *to = c;
    }
    macro_rules! orders {
        ($($n:literal)*) => {
            match order {
                $($n => {
                    let c = oldest.first_chunk::<$n>().copied().unwrap_or([0; $n]);
                    match mode {
                        WHOLE => lpc_loop::<WHOLE, $n>(x, &c, shift, out),
                        SPLIT_SUMS => lpc_loop::<SPLIT_SUMS, $n>(x, &c, shift, out),
                        _ => lpc_loop::<WIDE, $n>(x, &c, shift, out),
                    }
                })*
                _ => false,
            }
        };
    }
    orders!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32)
}

/// Sums in 32 bits.
const WHOLE: u8 = 0;
/// Sums of each sample's low [`SPLIT`] bits and of the rest, apart, in 32 bits each.
const SPLIT_SUMS: u8 = 1;
/// Sums in 64 bits.
const WIDE: u8 = 2;

/// Where samples are split for [`SPLIT_SUMS`].
const SPLIT: u32 = 12;

/// The largest low part.
const LOW: i32 = (1 << SPLIT) - 1;

/// [`lpc`] for order `N`, summing as `MODE` says: `c` holds the coefficients, the oldest
/// sample's first.
///
/// Residuals are worked out eight at a time: each coefficient multiplies a run of eight samples
/// into eight sums, which vector units take whole, rather than each residual's products being
/// summed across, which would leave a vector unit adding up its own lanes for every sample.
#[inline(never)]
fn lpc_loop<const MODE: u8, const N: usize>(
    x: &[i32],
    c: &[i32; N],
    shift: u32,
    out: &mut [i32],
) -> bool {
    let to = out.get_mut(N..x.len()).unwrap_or_default();
    let (chunks, rest) = to.as_chunks_mut::<8>();
    let mut ok = true;
    let mut put = |o: &mut i32, s: i32, sum: i64| {
        let e = i64::from(s) - (sum >> shift);
        ok &= fits(e);
        *o = e as i32;
    };
    for (index, chunk) in chunks.iter_mut().enumerate() {
        // The N samples before the chunk's eight, and those eight.
        let Some(span) = x.get(index * 8..index * 8 + N + 8) else {
            break;
        };
        let sums: [i64; 8] = match MODE {
            WHOLE => sums32(span, c).map(i64::from),
            SPLIT_SUMS => {
                let mut high = [0i32; 40];
                let mut low = [0i32; 40];
                for ((h, l), &v) in high.iter_mut().zip(low.iter_mut()).zip(span) {
                    (*h, *l) = (v >> SPLIT, v & LOW);
                }
                let high = sums32(high.get(..span.len()).unwrap_or_default(), c);
                let low = sums32(low.get(..span.len()).unwrap_or_default(), c);
                let mut sums = [0i64; 8];
                for ((s, h), l) in sums.iter_mut().zip(high).zip(low) {
                    *s = (i64::from(h) << SPLIT) + i64::from(l);
                }
                sums
            }
            _ => sums64(span, c),
        };
        let now = span.get(N..).unwrap_or_default();
        for ((o, &s), sum) in chunk.iter_mut().zip(now).zip(sums) {
            put(o, s, sum);
        }
    }
    // The last few, one at a time in 64 bits.
    let done = chunks.len() * 8;
    let windows = x.get(done..).unwrap_or_default().windows(N + 1);
    for (o, w) in rest.iter_mut().zip(windows) {
        let (&s, before) = w.split_last().unwrap_or((&0, &[]));
        let sum = c
            .iter()
            .zip(before)
            .map(|(&c, &b)| i64::from(c) * i64::from(b))
            .sum();
        put(o, s, sum);
    }
    ok
}

/// For each of the eight windows of `N` samples starting at the first eight of `span`, the sum
/// of `c` times them, in 32 bits; the caller knows the sums fit.
#[inline(always)]
fn sums32<const N: usize>(span: &[i32], c: &[i32; N]) -> [i32; 8] {
    let mut sums = [0i32; 8];
    for (&c, run) in c.iter().zip(span.windows(8)) {
        for (sum, &v) in sums.iter_mut().zip(run) {
            *sum = sum.wrapping_add(c.wrapping_mul(v));
        }
    }
    sums
}

/// [`sums32`] in 64 bits.
#[inline(always)]
fn sums64<const N: usize>(span: &[i32], c: &[i32; N]) -> [i64; 8] {
    let mut sums = [0i64; 8];
    for (&c, run) in c.iter().zip(span.windows(8)) {
        for (sum, &v) in sums.iter_mut().zip(run) {
            *sum += i64::from(c) * i64::from(v);
        }
    }
    sums
}

#[cfg(test)]
mod tests;
