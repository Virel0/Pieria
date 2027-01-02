//! Measures between blocks of samples, held by rows: what the searches compare predictions by. The
//! functions named `_twin` are plain Rust, for a processor without the vector instructions
//! [`crate::simd`] has code for.

use crate::simd;

/// The residual of `source` against `prediction`.
#[inline(always)]
pub(crate) fn residual<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    prediction: &[[u8; W]; H],
) -> [[i16; W]; H] {
    let mut out = [[0; W]; H];
    for ((out, s), p) in out.iter_mut().zip(source).zip(prediction) {
        for ((out, &s), &p) in out.iter_mut().zip(s).zip(p) {
            *out = i16::from(s) - i16::from(p);
        }
    }
    out
}

/// The mean of two predictions (8-273 and table 8-12's quarter samples).
#[inline(always)]
pub(crate) fn mean<const W: usize, const H: usize>(
    mut a: [[u8; W]; H],
    b: &[[u8; W]; H],
) -> [[u8; W]; H] {
    mean_into(&mut a, b);
    a
}

/// [`mean`] of `a` and `b`, in `a`'s place.
#[inline(always)]
pub(crate) fn mean_into<const W: usize, const H: usize>(a: &mut [[u8; W]; H], b: &[[u8; W]; H]) {
    for (a, b) in a.iter_mut().zip(b) {
        for (a, &b) in a.iter_mut().zip(b) {
            *a = ((u16::from(*a) + u16::from(b) + 1) >> 1) as u8;
        }
    }
}

/// The rounded means of the pairs of `above` and those of `below` under them, as far as `out` and
/// both go. A function of its own and each pair taken as one number of 16 bits, so that the
/// compiler knows `out` apart from the lines and makes sixteen means at a time: in its place in
/// the look ahead's loop over a picture it made them one by one on x86-64.
#[inline(never)]
pub(crate) fn halved(out: &mut [u8], above: &[[u8; 2]], below: &[[u8; 2]]) {
    for ((out, &above), &below) in out.iter_mut().zip(above).zip(below) {
        let (above, below) = (u16::from_le_bytes(above), u16::from_le_bytes(below));
        let sum = (above & 0xFF) + (above >> 8) + (below & 0xFF) + (below >> 8);
        *out = ((sum + 2) >> 2) as u8;
    }
}

/// The sum of absolute differences of `source` and the block of `rows`.
#[inline(always)]
pub(crate) fn sad<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    rows: &[&[u8; W]; H],
) -> u32 {
    simd::sad(simd::level(), source, rows)
}

/// [`sad`] in plain Rust.
#[inline(always)]
pub(crate) fn sad_twin<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    rows: &[&[u8; W]; H],
) -> u32 {
    let mut sum = 0;
    for (s, r) in source.iter().zip(rows) {
        let row = s.iter().zip(*r);
        sum += row.map(|(&a, &b)| u32::from(a.abs_diff(b))).sum::<u32>();
    }
    sum
}

/// The sum of absolute differences of `source` and the samples from column `x` of `lines` on, or
/// of its first lines alone, a multiple of eight, if they come to `limit`.
#[inline(always)]
pub(crate) fn sad_within<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    simd::sad_within(simd::level(), source, lines, x, limit)
}

/// [`sad_within`] in plain Rust.
pub(crate) fn sad_within_twin<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    let mut sum = 0;
    for (source, lines) in source.chunks(8).zip(lines.chunks(8)) {
        for (s, line) in source.iter().zip(lines) {
            sum += line_apart(s, line, x);
        }
        if sum >= limit {
            break;
        }
    }
    sum
}

/// The sum of absolute differences of `s` and the samples from `x` on, zeros if they aren't there.
#[inline(always)]
fn line_apart<const W: usize>(s: &[u8; W], from: &[u8], x: usize) -> u32 {
    let line = from.get(x..).and_then(<[u8]>::first_chunk::<W>);
    let pairs = s.iter().zip(line.unwrap_or(&[0; W]));
    pairs.map(|(a, &b)| u32::from(a.abs_diff(b))).sum()
}

/// The sum of absolute differences of `source` and the block of `plane`, of `stride` samples a
/// line, that starts at `start`.
#[inline(always)]
pub(crate) fn sad_plane<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    simd::sad_plane(simd::level(), source, plane, start, stride)
}

/// [`sad_plane`] in plain Rust.
pub(crate) fn sad_plane_twin<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    let mut sum = 0;
    for (n, s) in source.iter().enumerate() {
        sum += line_apart(s, plane, start + n * stride);
    }
    sum
}

/// Of each 8x8 block of a macroblock, in raster order, the sum of its samples and that of their
/// squares.
#[inline(always)]
pub(crate) fn sums(y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    simd::sums(simd::level(), y)
}

/// [`sums`] in plain Rust.
pub(crate) fn sums_twin(y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    let mut out = [[0; 2]; 4];
    for (n, line) in y.iter().enumerate() {
        for (half, eight) in line.as_chunks::<8>().0.iter().enumerate() {
            if let Some([sum, squares]) = out.get_mut(n / 8 * 2 + half) {
                for s in eight.map(u32::from) {
                    *sum += s;
                    *squares += s * s;
                }
            }
        }
    }
    out
}

/// The sum of squared differences of two blocks whose width is a multiple of 8.
#[inline(always)]
pub(crate) fn squares<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::squares(simd::level(), a, b)
}

/// [`squares`] in plain Rust.
#[inline(always)]
pub(crate) fn squares_twin<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    let mut sum = 0;
    for (a, b) in a.iter().zip(b) {
        for (&a, &b) in a.iter().zip(b) {
            let apart = i16::from(a) - i16::from(b);
            sum += i32::from(apart) * i32::from(apart);
        }
    }
    sum as u32
}

/// Eight lanes' sums and differences.
#[inline(always)]
fn butterfly(a: [i16; 8], b: [i16; 8]) -> ([i16; 8], [i16; 8]) {
    let (mut s, mut d) = ([0; 8], [0; 8]);
    for (((s, d), &a), &b) in s.iter_mut().zip(d.iter_mut()).zip(&a).zip(&b) {
        (*s, *d) = (a + b, a - b);
    }
    (s, d)
}

/// The sum of absolute values of the 4x4 Hadamard transforms of two 4x4 blocks side by side,
/// halved.
#[inline(always)]
fn satd_8x4([a, b, c, d]: [[i16; 8]; 4]) -> u32 {
    let ((s0, d0), (s1, d1)) = (butterfly(a, b), butterfly(c, d));
    let ((a, b), (c, d)) = (butterfly(s0, s1), butterfly(d0, d1));
    let mut sum = 0u32;
    for row in [a, b, c, d] {
        let [r0, r1, r2, r3, r4, r5, r6, r7] = row;
        // Across: each half's sums and differences of neighbours, then of those.
        let near = [r0 + r1, r0 - r1, r4 + r5, r4 - r5];
        let far = [r2 + r3, r2 - r3, r6 + r7, r6 - r7];
        for (&a, &b) in near.iter().zip(&far) {
            // |a + b| + |a - b| is twice the larger magnitude, which takes in the halving.
            sum += u32::from(a.unsigned_abs().max(b.unsigned_abs()));
        }
    }
    sum
}

/// The sum of absolute transformed differences of two blocks whose sides are multiples of 4
/// and whose width is one of 8.
#[inline(always)]
pub(crate) fn satd<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::satd(simd::level(), a, b)
}

/// [`satd`] in plain Rust.
pub(crate) fn satd_twin<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    let r = residual(a, b);
    let mut sum = 0;
    for four in r.as_chunks::<4>().0 {
        for x in (0..W).step_by(8) {
            let part = |row: &[i16; W]| {
                let eight = row.get(x..).and_then(<[i16]>::first_chunk::<8>);
                eight.copied().unwrap_or_default()
            };
            let [r0, r1, r2, r3] = four;
            sum += satd_8x4([part(r0), part(r1), part(r2), part(r3)]);
        }
    }
    sum
}

/// [`satd`] of two 4x4 blocks.
#[inline(always)]
pub(crate) fn satd_4x4(a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    simd::satd_4x4(simd::level(), a, b)
}

/// [`satd_4x4`] in plain Rust.
pub(crate) fn satd_4x4_twin(a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    let wide = residual(a, b).map(|[a, b, c, d]| [a, b, c, d, 0, 0, 0, 0]);
    satd_8x4(wide)
}

/// The sum of absolute values of the 8x8 Hadamard transforms of the blocks' difference, a
/// quarter of it, which puts it on [`satd`]'s scale: what an 8x8 transform is judged by.
#[inline(always)]
pub(crate) fn satd_8x8<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::satd_8x8(simd::level(), a, b)
}

/// [`satd_8x8`] in plain Rust.
pub(crate) fn satd_8x8_twin<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    let r = residual(a, b);
    let mut sum = 0;
    for eight in r.as_chunks::<8>().0 {
        for x in (0..W).step_by(8) {
            let rows = eight.each_ref().map(|row| {
                let part = row.get(x..).and_then(<[i16]>::first_chunk::<8>);
                part.copied().unwrap_or_default()
            });
            sum += (hadamard_8(rows) + 2) >> 2;
        }
    }
    sum
}

/// The sum of absolute values of an 8x8 block's Hadamard transform.
#[inline(always)]
fn hadamard_8(rows: [[i16; 8]; 8]) -> u32 {
    let down = |[a, b, c, d, e, f, g, h]: [[i16; 8]; 8]| {
        let ((a, b), (c, d)) = (butterfly(a, b), butterfly(c, d));
        let ((e, f), (g, h)) = (butterfly(e, f), butterfly(g, h));
        let ((a, c), (b, d)) = (butterfly(a, c), butterfly(b, d));
        let ((e, g), (f, h)) = (butterfly(e, g), butterfly(f, h));
        let ((a, e), (b, f)) = (butterfly(a, e), butterfly(b, f));
        let ((c, g), (d, h)) = (butterfly(c, g), butterfly(d, h));
        [a, b, c, d, e, f, g, h]
    };
    let once = down(rows);
    let turned: [[i16; 8]; 8] = std::array::from_fn(|y| {
        std::array::from_fn(|x| once.get(x).and_then(|r| r.get(y)).copied().unwrap_or(0))
    });
    down(turned)
        .iter()
        .flatten()
        .map(|v| u32::from(v.unsigned_abs()))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise<const W: usize, const H: usize>(seed: u32) -> [[u8; W]; H] {
        let mut s = seed.wrapping_mul(2_654_435_761) | 1;
        std::array::from_fn(|_| {
            std::array::from_fn(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s >> 11) as u8
            })
        })
    }

    /// The Hadamard matrix's entry at row `i`, column `j`.
    fn sign(i: usize, j: usize) -> i32 {
        if (i & j).count_ones().is_multiple_of(2) {
            1
        } else {
            -1
        }
    }

    /// The sum over the `N`-square blocks of the absolute values of `H d H`, by the definition.
    fn model<const N: usize>(a: &[[u8; 16]; 16], b: &[[u8; 16]; 16]) -> Vec<u32> {
        let mut sums = Vec::new();
        for (by, bx) in (0..16 / N).flat_map(|y| (0..16 / N).map(move |x| (y, x))) {
            let mut sum = 0;
            for (i, j) in (0..N).flat_map(|i| (0..N).map(move |j| (i, j))) {
                let mut v = 0;
                for (y, x) in (0..N).flat_map(|y| (0..N).map(move |x| (y, x))) {
                    let d =
                        i32::from(a[by * N + y][bx * N + x]) - i32::from(b[by * N + y][bx * N + x]);
                    v += d * sign(i, y) * sign(j, x);
                }
                sum += v.unsigned_abs();
            }
            sums.push(sum);
        }
        sums
    }

    #[test]
    fn measures_match_their_definitions() {
        for seed in 1..30 {
            let (a, b) = (noise::<16, 16>(seed), noise::<16, 16>(seed + 100));
            let sad: u32 = a
                .iter()
                .flatten()
                .zip(b.iter().flatten())
                .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                .sum();
            assert_eq!(super::sad(&a, &b.each_ref()), sad);
            let fours = model::<4>(&a, &b);
            assert_eq!(satd(&a, &b), fours.iter().sum::<u32>() / 2);
            let eights: u32 = model::<8>(&a, &b).iter().map(|s| (s + 2) >> 2).sum();
            assert_eq!(satd_8x8(&a, &b), eights);
            let (a, b) = (noise::<4, 4>(seed), noise::<4, 4>(seed + 100));
            let wide = |b: [[u8; 4]; 4]| -> [[u8; 16]; 16] {
                std::array::from_fn(|y| {
                    std::array::from_fn(|x| if x < 4 && y < 4 { b[y][x] } else { 0 })
                })
            };
            assert_eq!(satd_4x4(&a, &b), model::<4>(&wide(a), &wide(b))[0] / 2);
        }
    }
}
