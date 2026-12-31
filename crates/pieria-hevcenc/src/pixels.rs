//! Sums over blocks of samples: how far a prediction is from what it predicts.

use crate::sample::Sample;
use crate::simd;

/// Lines of samples: the first starts the slice, and each starts `stride` samples after the one
/// before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lines<'a, T> {
    /// The samples.
    pub(crate) data: &'a [T],
    /// How far apart the lines are, over 0.
    pub(crate) stride: usize,
}

impl<'a, T> Lines<'a, T> {
    /// The lines from sample `x` of line `y` on.
    #[inline(always)]
    pub(crate) fn from(data: &'a [T], stride: usize, [x, y]: [usize; 2]) -> Self {
        let data = data.get(y * stride + x..).unwrap_or_default();
        Self { data, stride }
    }

    /// Each line, up to the start of the next or to the last sample there is.
    #[inline(always)]
    pub(crate) fn iter(self) -> impl Iterator<Item = &'a [T]> {
        self.data.chunks(self.stride)
    }

    /// The first `n` samples of each of the eight lines from line `y` on, by eights: none of a
    /// line that isn't there.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub(crate) fn eight(self, y: usize, n: usize) -> [&'a [[T; 8]]; 8] {
        let mut rest = self.data.get(y * self.stride..).unwrap_or_default();
        std::array::from_fn(|_| {
            let line = rest.get(..n).unwrap_or_default();
            rest = rest.get(self.stride..).unwrap_or_default();
            line.as_chunks().0
        })
    }

    /// Whether these are the lines of `other`: the very same ones, not just alike.
    #[inline(always)]
    pub(crate) fn same(self, other: Self) -> bool {
        std::ptr::eq(self.data, other.data) && self.stride == other.stride
    }
}

/// The sum of absolute differences of two blocks `width` across, given as their lines.
#[cfg(any(test, feature = "kernels"))]
#[inline(always)]
pub(crate) fn sad<'a, T: Sample>(
    a: impl Iterator<Item = &'a [T]>,
    b: impl Iterator<Item = &'a [T]>,
    width: usize,
) -> u32 {
    sad_within(a, b, width, u64::MAX)
}

/// The sum of absolute differences of two blocks `width` across, given as their lines, or any
/// sum past `most` if it is past it.
#[inline(always)]
pub(crate) fn sad_within<'a, T: Sample>(
    a: impl Iterator<Item = &'a [T]>,
    b: impl Iterator<Item = &'a [T]>,
    width: usize,
    most: u64,
) -> u32 {
    let at = simd::level();
    let mut sum = 0;
    for (y, (a, b)) in a.zip(b).enumerate() {
        if let (Some(a), Some(b)) = (a.get(..width), b.get(..width)) {
            sum += T::apart(at, a, b);
        }
        // Asked every eight lines, as asking takes time too.
        if y % 8 == 7 && u64::from(sum) > most {
            break;
        }
    }
    sum
}

/// The sum of the absolute differences of the blocks `n` across and `high` down that `a` and `b`
/// start with, or any sum past `most` if it is past it.
#[inline(always)]
pub(crate) fn sad_twin<T: Sample>(
    a: Lines<'_, T>,
    b: Lines<'_, T>,
    [n, high]: [usize; 2],
    most: u64,
) -> u32 {
    sad_within(a.iter().take(high), b.iter(), n, most)
}

/// The sum of the absolute differences of two lines, as long as the shorter.
#[inline(always)]
pub(crate) fn apart_twin<V: Copy + Into<i32>>(a: &[V], b: &[V]) -> u32 {
    let each = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| (a.into() - b.into()).unsigned_abs());
    each.sum()
}

/// The block `n` across that `from`'s lines start with, less `pred`, into `out`.
#[inline(always)]
pub(crate) fn residual<'a, T: Sample>(
    from: impl Iterator<Item = &'a [T]>,
    pred: &[u16],
    n: usize,
    out: &mut [i16],
) {
    let lines = from.zip(pred.chunks_exact(n)).zip(out.chunks_exact_mut(n));
    for ((from, pred), out) in lines.take(n) {
        for ((&f, &p), o) in from.iter().zip(pred).zip(out) {
            *o = (Into::<i32>::into(f) - i32::from(p)) as i16;
        }
    }
}

/// The sum of squared differences between the block `n` across that `from`'s lines start with
/// and `other`.
#[inline(always)]
pub(crate) fn squares<'a, T: Sample>(
    from: impl Iterator<Item = &'a [T]>,
    other: &[u16],
    n: usize,
) -> u64 {
    let mut sum = 0;
    for (from, other) in from.zip(other.chunks_exact(n)).take(n) {
        // A line's sum is within 32 bits, and each difference within 16.
        let line = from.iter().zip(other);
        let squared = line.map(|(&f, &o)| {
            let d = (Into::<i32>::into(f) - i32::from(o)) as i16;
            (i32::from(d) * i32::from(d)) as u32
        });
        sum += u64::from(squared.sum::<u32>());
    }
    sum
}

/// The sum of squared differences between the blocks of `n` samples that `from` and `other`
/// start with.
#[inline(always)]
pub(crate) fn squares_twin<T: Sample>(from: Lines<'_, T>, other: Lines<'_, u16>, n: usize) -> u64 {
    let lines = from.iter().zip(other.iter()).take(n);
    let lines = lines.map(|(from, other)| {
        let (from, other) = (from.get(..n), other.get(..n));
        let (from, other) = (from.unwrap_or_default(), other.unwrap_or_default());
        squares([from].into_iter(), other, n)
    });
    lines.sum()
}

/// `pred` plus `residual` within `depth` bits, in place: blocks `n` across.
#[inline(always)]
pub(crate) fn add(pred: &mut [u16], residual: &[i16], depth: u32) {
    // Within 16 bits, as a sum past them is past the samples' range too.
    let most = ((1i32 << depth) - 1) as i16;
    for (p, &r) in pred.iter_mut().zip(residual) {
        *p = (*p as i16).saturating_add(r).clamp(0, most) as u16;
    }
}

/// A Hadamard transform of 8 values.
#[inline(always)]
fn hadamard8([a, b, c, d, e, f, g, h]: [i32; 8]) -> [i32; 8] {
    let s = [a + e, b + f, c + g, d + h, a - e, b - f, c - g, d - h];
    let t = [
        s[0] + s[2],
        s[1] + s[3],
        s[0] - s[2],
        s[1] - s[3],
        s[4] + s[6],
        s[5] + s[7],
        s[4] - s[6],
        s[5] - s[7],
    ];
    [
        t[0] + t[1],
        t[0] - t[1],
        t[2] + t[3],
        t[2] - t[3],
        t[4] + t[5],
        t[4] - t[5],
        t[6] + t[7],
        t[6] - t[7],
    ]
}

/// The sums and the differences of two lines.
#[inline(always)]
fn both(a: [i32; 8], b: [i32; 8]) -> ([i32; 8], [i32; 8]) {
    let (mut sums, mut differences) = ([0; 8], [0; 8]);
    let pairs = a.iter().zip(&b);
    for ((s, d), (&a, &b)) in sums.iter_mut().zip(&mut differences).zip(pairs) {
        (*s, *d) = (a + b, a - b);
    }
    (sums, differences)
}

/// The sum of the absolute values of the Hadamard transform of 8 lines of 8.
#[inline(always)]
fn hadamard_sum(lines: [[i32; 8]; 8]) -> u32 {
    let [a, b, c, d, e, f, g, h] = lines.map(hadamard8);
    // The same transform down the columns, a line at a time.
    let ((a, e), (b, f), (c, g), (d, h)) = (both(a, e), both(b, f), both(c, g), both(d, h));
    let ((a, c), (b, d), (e, g), (f, h)) = (both(a, c), both(b, d), both(e, g), both(f, h));
    let pairs = [both(a, b), both(c, d), both(e, f), both(g, h)];
    let line = |l: [i32; 8]| l.iter().map(|v| v.unsigned_abs()).sum::<u32>();
    pairs.iter().map(|&(s, d)| line(s) + line(d)).sum()
}

/// The sum of the magnitudes of the Hadamard transform of 8 lines of 8.
pub(crate) fn hadamard_twin(block: &[[i16; 8]; 8]) -> u32 {
    hadamard_sum(block.map(|line| line.map(i32::from)))
}

/// The sum of the magnitudes of the Hadamard transforms of the 8x8 blocks of `residual`, `n`
/// across with `n` at least 8, and the largest block's. `narrow` says that the residual is of
/// samples of up to 10 bits, for whose sums 16 bits do.
fn sums(residual: &[i16], n: usize, narrow: bool) -> [u32; 2] {
    let at = simd::level();
    let (mut sum, mut most) = (0u32, 0u32);
    for band in residual.chunks_exact(8 * n).take(n / 8) {
        for x in (0..n).step_by(8) {
            let mut block = [[0i16; 8]; 8];
            for (to, line) in block.iter_mut().zip(band.chunks_exact(n)) {
                if let Some(from) = line.get(x..).and_then(<[i16]>::first_chunk::<8>) {
                    *to = *from;
                }
            }
            let part = if narrow {
                simd::hadamard(at, &block)
            } else {
                hadamard_twin(&block)
            };
            (sum, most) = (sum + part, most.max(part));
        }
    }
    [sum, most]
}

/// The sum of the absolute values of the Hadamard transforms of the 8x8 blocks of `residual`,
/// `n` across with `n` at least 8, or of its one 4x4 block: what a prediction leaves, as a
/// transform would see it. `narrow` is as [`sums`] has it.
#[cfg(any(test, feature = "kernels"))]
pub(crate) fn satd(residual: &[i16], n: usize, narrow: bool) -> u32 {
    if n < 8 {
        return satd4(residual);
    }
    let [sum, _] = sums(residual, n, narrow);
    (sum + 2) >> 2
}

/// What a prediction leaves of the block of `n` samples that `source` starts with, after a
/// Hadamard transform of each 8x8: a quarter of the magnitudes' sum, and of the largest 8x8's.
/// The prediction is the mean of the blocks that `means` start with, rounded up. `n` is a
/// multiple of 8 up to 64.
#[inline(always)]
pub(crate) fn left<T: Sample>(
    source: Lines<'_, T>,
    means: [Lines<'_, u16>; 2],
    n: usize,
) -> [u32; 2] {
    T::left(simd::level(), source, means, n).map(|sum| (sum + 2) >> 2)
}

/// [`left`]'s sums, in plain Rust but for the transforms.
#[inline(always)]
pub(crate) fn left_twin<T: Sample>(
    source: Lines<'_, T>,
    [a, b]: [Lines<'_, u16>; 2],
    n: usize,
) -> [u32; 2] {
    let mut residual = [0i16; 64 * 64];
    let means = a.iter().zip(b.iter());
    let lines = residual.chunks_exact_mut(n).zip(source.iter().zip(means));
    for (out, (source, (a, b))) in lines.take(n) {
        for ((o, &s), (&a, &b)) in out.iter_mut().zip(source).zip(a.iter().zip(b)) {
            *o = (Into::<i32>::into(s) - i32::from((a + b + 1) >> 1)) as i16;
        }
    }
    sums(residual.get(..n * n).unwrap_or_default(), n, true)
}

/// Lines for columns of the block of `n` samples that `block` holds.
pub(crate) fn turn_twin(n: usize, block: &mut [u16]) {
    for y in 1..n {
        for x in 0..y {
            let (low, high) = (x * n + y, y * n + x);
            if let Some((first, second)) = block.split_at_mut_checked(high)
                && let (Some(a), Some(b)) = (first.get_mut(low), second.first_mut())
            {
                std::mem::swap(a, b);
            }
        }
    }
}

/// [`satd`] of one block of 4x4.
#[cfg(any(test, feature = "kernels"))]
fn satd4(residual: &[i16]) -> u32 {
    let mut block = [[0i32; 4]; 4];
    let across = |[a, b, c, d]: [i32; 4]| {
        let (s, t, u, v) = (a + c, b + d, a - c, b - d);
        [s + t, s - t, u + v, u - v]
    };
    for (to, from) in block.iter_mut().zip(residual.as_chunks::<4>().0) {
        *to = across(from.map(i32::from));
    }
    let [a, b, c, d] = block;
    let mut sum = 0u32;
    for i in 0..4 {
        let pick = |line: [i32; 4]| line.get(i).copied().unwrap_or(0);
        let column = across([pick(a), pick(b), pick(c), pick(d)]);
        sum += column.iter().map(|c| c.unsigned_abs()).sum::<u32>();
    }
    (sum + 1) >> 1
}

#[cfg(test)]
mod tests;
