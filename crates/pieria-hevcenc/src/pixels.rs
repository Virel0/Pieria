//! Sums over blocks of samples: how far a prediction is from what it predicts.

use crate::sample::Sample;

/// The sum of absolute differences of two blocks `width` across, given as their lines.
#[inline(always)]
pub(crate) fn sad<'a, T: Sample>(
    a: impl Iterator<Item = &'a [T]>,
    b: impl Iterator<Item = &'a [T]>,
    width: usize,
) -> u32 {
    let mut sum = 0;
    for (a, b) in a.zip(b) {
        let line = a.iter().zip(b).take(width);
        sum += line
            .map(|(&a, &b)| (Into::<i32>::into(a) - Into::<i32>::into(b)).unsigned_abs())
            .sum::<u32>();
    }
    sum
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
        let line = from.iter().zip(other);
        sum += line
            .map(|(&f, &o)| {
                let d = Into::<i32>::into(f) - i32::from(o);
                (d * d) as u64
            })
            .sum::<u64>();
    }
    sum
}

/// `pred` plus `residual` within `depth` bits, in place: blocks `n` across.
#[inline(always)]
pub(crate) fn add(pred: &mut [u16], residual: &[i16], depth: u32) {
    let most = (1 << depth) - 1;
    for (p, &r) in pred.iter_mut().zip(residual) {
        *p = (i32::from(*p) + i32::from(r)).clamp(0, most) as u16;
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

/// The sum of the absolute values of the Hadamard transforms of the 8x8 blocks of `residual`,
/// `n` across with `n` at least 8, or of its one 4x4 block: what a prediction leaves, as a
/// transform would see it.
pub(crate) fn satd(residual: &[i16], n: usize) -> u32 {
    if n < 8 {
        return satd4(residual);
    }
    let mut sum = 0u32;
    for band in residual.chunks_exact(8 * n).take(n / 8) {
        for x in (0..n).step_by(8) {
            let mut block = [[0i32; 8]; 8];
            for (to, line) in block.iter_mut().zip(band.chunks_exact(n)) {
                let from = line.get(x..x + 8).unwrap_or_default();
                for (t, &f) in to.iter_mut().zip(from) {
                    *t = i32::from(f);
                }
            }
            sum += hadamard_sum(block);
        }
    }
    (sum + 2) >> 2
}

/// [`satd`] of one block of 4x4.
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
