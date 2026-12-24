//! One stage of the inverse transforms (ITU-T H.265, 8.6.4.2): the one-dimensional inverse DCT
//! of 4 to 32 samples and the inverse DST of 4, on four columns at a time.
//!
//! The DCT's matrix is symmetric: its even rows are the DCT of half the size, and its odd rows
//! give the second half of the samples the negated values of the first. So a size's sums are
//! those of the odd rows, added to and taken from the half size's.

use super::Kind;
use super::matrix::DCT;

/// The inverse DST's coefficients (8-316), by frequency then by sample.
pub(crate) const DST: [[i32; 4]; 4] = [
    [29, 55, 74, 84],
    [74, 74, 0, -74],
    [84, -29, -74, 55],
    [55, -84, 74, -29],
];

/// The same line of four columns.
type Four = [i32; 4];

/// Transforms the first `columns` columns of the `n` by `n` block `input`, whose lines past
/// the first `used` are zero, rounding by `shift`. The output has lines and columns swapped:
/// each column transformed is a line of `out`. The twin of [`crate::simd::stage`].
pub(crate) fn run(
    kind: Kind,
    input: &[i16],
    n: usize,
    [used, columns]: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    // The size is known as each is compiled, so that a small block costs no more than its own.
    match (kind, n) {
        (Kind::Dst, _) => block::<4>(dst, input, [used, columns], shift, out),
        (_, 4) => block::<4>(dct, input, [used, columns], shift, out),
        (_, 8) => block::<8>(dct, input, [used, columns], shift, out),
        (_, 16) => block::<16>(dct, input, [used, columns], shift, out),
        _ => block::<32>(dct, input, [used, columns], shift, out),
    }
}

/// [`run`] for a block of `N`, whose columns `sums` transforms.
#[inline(always)]
fn block<const N: usize>(
    sums: impl Fn(&[Four; N], usize, &mut [Four; N]),
    input: &[i16],
    [used, columns]: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    let round = 1 << (shift - 1);
    for (x, out) in (0..columns).step_by(4).zip(out.chunks_exact_mut(4 * N)) {
        let mut lines = [[0i32; 4]; N];
        for (to, from) in lines.iter_mut().zip(input.as_chunks::<N>().0).take(used) {
            if let Some(from) = from.get(x..).and_then(|f| f.first_chunk::<4>()) {
                *to = from.map(i32::from);
            }
        }
        let mut done = [[0; 4]; N];
        sums(&lines, used, &mut done);
        let [a, b, c, d] = out.as_chunks_mut::<N>().0 else {
            return;
        };
        let to = a.iter_mut().zip(b).zip(c).zip(d);
        for ((((a, b), c), d), sum) in to.zip(&done) {
            [*a, *b, *c, *d] = sum.map(|v| super::clip16((v + round) >> shift));
        }
    }
}

/// Adds `by` times `v` to `sum`.
#[inline(always)]
fn accumulate(sum: &mut Four, by: i32, v: &Four) {
    for (s, v) in sum.iter_mut().zip(v) {
        *s += by * v;
    }
}

#[inline(always)]
fn dst(lines: &[Four; 4], _: usize, out: &mut [Four; 4]) {
    for (row, v) in DST.iter().zip(lines) {
        for (sum, &by) in out.iter_mut().zip(row) {
            accumulate(sum, by, v);
        }
    }
}

#[inline(always)]
fn dct<const N: usize>(lines: &[Four; N], used: usize, out: &mut [Four; N]) {
    // The DCT of 2, of the first line and the middle one.
    let first = lines.first().copied().unwrap_or_default();
    let middle = lines.get(N / 2).copied().unwrap_or_default();
    if let [a, b, ..] = &mut out[..] {
        for (((a, b), f), m) in a.iter_mut().zip(b).zip(first).zip(middle) {
            (*a, *b) = (64 * (f + m), 64 * (f - m));
        }
    }
    let mut size = 4;
    while size <= N {
        let (step, every) = (N / size, 32 / size);
        let mut odd = [[0; 4]; N];
        for j in (1..size).step_by(2).take_while(|j| j * step < used) {
            let (Some(row), Some(v)) = (DCT.get(j * every), lines.get(j * step)) else {
                break;
            };
            for (sum, &by) in odd.iter_mut().zip(row).take(size / 2) {
                accumulate(sum, i32::from(by), v);
            }
        }
        let (low, high) = out.split_at_mut(size / 2);
        for ((e, o), far) in low
            .iter_mut()
            .zip(&odd)
            .zip(high.iter_mut().take(size / 2).rev())
        {
            for ((e, o), far) in e.iter_mut().zip(o).zip(far) {
                (*e, *far) = (*e + o, *e - o);
            }
        }
        size *= 2;
    }
}
