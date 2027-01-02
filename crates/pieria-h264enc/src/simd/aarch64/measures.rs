//! Sums of differences, plain and transformed, with NEON.

use std::arch::aarch64::{
    int16x8_t, uint16x8_t, vabal_u8, vabdq_u8, vabsq_s16, vaddlvq_u16, vaddq_s16, vaddq_u16,
    vaddv_u16, vaddvq_u32, vdupq_n_u16, vdupq_n_u32, vget_high_u16, vget_low_u8, vget_low_u16,
    vmaxq_s16, vmull_high_u8, vmull_u8, vpadalq_u8, vpadalq_u16, vreinterpretq_s16_s32,
    vreinterpretq_s16_s64, vreinterpretq_s16_u16, vreinterpretq_s32_s16, vreinterpretq_s64_s16,
    vreinterpretq_u16_s16, vsubl_u8, vsubq_s16, vtrn1q_s16, vtrn1q_s32, vtrn1q_s64, vtrn2q_s16,
    vtrn2q_s32, vtrn2q_s64,
};

use super::{load_8, load_16};

/// [`crate::pixels::sad`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn sad<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    rows: &[&[u8; W]; H],
) -> u32 {
    neon!(sad_neon(source, rows))
}

/// [`crate::pixels::sad_within`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn sad_within<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    neon!(sad_within_neon(source, lines, x, limit))
}

/// [`crate::pixels::sad_plane`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn sad_plane<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    neon!(sad_plane_neon(source, plane, start, stride))
}

/// [`crate::pixels::satd`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn satd<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    neon!(satd_neon(a, b))
}

/// [`crate::pixels::satd_4x4`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn satd_4x4(a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    neon!(satd_4x4_neon(a, b))
}

/// [`crate::pixels::satd_8x8`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn satd_8x8<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    neon!(satd_8x8_neon(a, b))
}

/// [`crate::pixels::squares`] on aarch64: the twin, which the compiler builds with NEON as it
/// stands.
#[inline(always)]
pub(in crate::simd) fn squares<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    crate::pixels::squares_twin(a, b)
}

/// [`crate::pixels::sums`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn sums(y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    neon!(sums_neon(y))
}

/// Eight lines at a time: a 16-bit lane takes two samples a line, a 32-bit one two squares.
#[inline]
#[target_feature(enable = "neon")]
fn sums_neon(y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    let mut out = [[0; 2]; 4];
    for (lines, out) in y.as_chunks::<8>().0.iter().zip(out.as_chunks_mut::<2>().0) {
        let mut sum = vdupq_n_u16(0);
        let (mut left, mut right) = (vdupq_n_u32(0), vdupq_n_u32(0));
        for line in lines {
            let v = load_16(line, 0);
            sum = vpadalq_u8(sum, v);
            left = vpadalq_u16(left, vmull_u8(vget_low_u8(v), vget_low_u8(v)));
            right = vpadalq_u16(right, vmull_high_u8(v, v));
        }
        *out = [
            [vaddv_u16(vget_low_u16(sum)).into(), vaddvq_u32(left)],
            [vaddv_u16(vget_high_u16(sum)).into(), vaddvq_u32(right)],
        ];
    }
    out
}

/// Blocks of up to 16 lines: a 16-bit lane takes two differences a line at most.
#[inline]
#[target_feature(enable = "neon")]
fn sad_neon<const W: usize, const H: usize>(source: &[[u8; W]; H], rows: &[&[u8; W]; H]) -> u32 {
    const { assert!(W.is_multiple_of(8) && H <= 16) };
    let mut sum = vdupq_n_u16(0);
    for (s, r) in source.iter().zip(rows) {
        let (s, r) = (s.as_slice(), r.as_slice());
        if W == 8 {
            sum = vabal_u8(sum, load_8(s, 0), load_8(r, 0));
        }
        for x in (0..W / 16).map(|x| 16 * x) {
            sum = vpadalq_u8(sum, vabdq_u8(load_16(s, x), load_16(r, x)));
        }
    }
    vaddlvq_u16(sum)
}

#[target_feature(enable = "neon")]
fn sad_within_neon<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    const { assert!(W == 8 || W == 16) };
    let mut total = 0;
    for (source, lines) in source.chunks(8).zip(lines.chunks(8)) {
        let mut sum = vdupq_n_u16(0);
        for (s, line) in source.iter().zip(lines) {
            sum = if W == 8 {
                vabal_u8(sum, load_8(s, 0), load_8(line, x))
            } else {
                vpadalq_u8(sum, vabdq_u8(load_16(s, 0), load_16(line, x)))
            };
        }
        total += vaddlvq_u16(sum);
        if total >= limit {
            break;
        }
    }
    total
}

#[target_feature(enable = "neon")]
fn sad_plane_neon<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    const { assert!(W == 8 && H <= 16) };
    let mut sum = vdupq_n_u16(0);
    for (n, s) in source.iter().enumerate() {
        sum = vabal_u8(sum, load_8(s, 0), load_8(plane, start + n * stride));
    }
    vaddlvq_u16(sum)
}

/// Sums and differences.
#[inline]
#[target_feature(enable = "neon")]
fn butterfly(a: int16x8_t, b: int16x8_t) -> (int16x8_t, int16x8_t) {
    (vaddq_s16(a, b), vsubq_s16(a, b))
}

/// The even lanes of `a` and `b` in turn, and the odd ones.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn trade_1(a: int16x8_t, b: int16x8_t) -> (int16x8_t, int16x8_t) {
    (vtrn1q_s16(a, b), vtrn2q_s16(a, b))
}

/// [`trade_1`] for pairs of lanes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn trade_2(a: int16x8_t, b: int16x8_t) -> (int16x8_t, int16x8_t) {
    let (a, b) = (vreinterpretq_s32_s16(a), vreinterpretq_s32_s16(b));
    (
        vreinterpretq_s16_s32(vtrn1q_s32(a, b)),
        vreinterpretq_s16_s32(vtrn2q_s32(a, b)),
    )
}

/// [`trade_1`] for halves.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn trade_4(a: int16x8_t, b: int16x8_t) -> (int16x8_t, int16x8_t) {
    let (a, b) = (vreinterpretq_s64_s16(a), vreinterpretq_s64_s16(b));
    (
        vreinterpretq_s16_s64(vtrn1q_s64(a, b)),
        vreinterpretq_s16_s64(vtrn2q_s64(a, b)),
    )
}

/// The larger magnitude of each lane: half of `|a + b| + |a − b|`.
#[inline]
#[target_feature(enable = "neon")]
fn larger((a, b): (int16x8_t, int16x8_t)) -> uint16x8_t {
    vreinterpretq_u16_s16(vmaxq_s16(vabsq_s16(a), vabsq_s16(b)))
}

/// Half the magnitudes of the 4x4 Hadamard transforms of two blocks side by side, to be added
/// up: at most 4080 a lane from differences of samples.
#[inline]
#[target_feature(enable = "neon")]
fn fours([a, b, c, d]: [int16x8_t; 4]) -> uint16x8_t {
    let ((s0, d0), (s1, d1)) = (butterfly(a, b), butterfly(c, d));
    let ((a, b), (c, d)) = (butterfly(s0, s1), butterfly(d0, d1));
    // Across: neighbours, of two lines at once, then those a pair apart.
    let ((a, b), (c, d)) = (trade_1(a, b), trade_1(c, d));
    let ((s0, d0), (s1, d1)) = (butterfly(a, b), butterfly(c, d));
    vaddq_u16(larger(trade_2(s0, s1)), larger(trade_2(d0, d1)))
}

/// The differences of the 8 samples from column `x` of two lines.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn apart(a: &[u8], b: &[u8], x: usize) -> int16x8_t {
    vreinterpretq_s16_u16(vsubl_u8(load_8(a, x), load_8(b, x)))
}

/// Blocks of up to 16x16, whose eight parts of 8x4 a 16-bit lane has room for.
#[inline]
#[target_feature(enable = "neon")]
fn satd_neon<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    const { assert!(W.is_multiple_of(8) && W <= 16 && H <= 16) };
    let mut sum = vdupq_n_u16(0);
    for ([a0, a1, a2, a3], [b0, b1, b2, b3]) in a.as_chunks().0.iter().zip(b.as_chunks().0) {
        for x in (0..W).step_by(8) {
            let rows = [
                apart(a0, b0, x),
                apart(a1, b1, x),
                apart(a2, b2, x),
                apart(a3, b3, x),
            ];
            sum = vaddq_u16(sum, fours(rows));
        }
    }
    vaddlvq_u16(sum)
}

#[inline]
#[target_feature(enable = "neon")]
fn satd_4x4_neon(a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    let ([a01, a23], [b01, b23]) = (halved(a), halved(b));
    let top = vreinterpretq_s16_u16(vsubl_u8(a01, b01));
    let bottom = vreinterpretq_s16_u16(vsubl_u8(a23, b23));
    // Down, lines 0 and 1 being the halves of one register and 2 and 3 of the other: those
    // two apart, then neighbours.
    let (s, d) = butterfly(top, bottom);
    let (s, d) = trade_4(s, d);
    let (s, d) = butterfly(s, d);
    let (s, d) = trade_1(s, d);
    let (s, d) = butterfly(s, d);
    vaddlvq_u16(larger(trade_2(s, d)))
}

/// A 4x4 block's lines in two registers, two to each.
#[inline]
#[target_feature(enable = "neon")]
fn halved(block: &[[u8; 4]; 4]) -> [std::arch::aarch64::uint8x8_t; 2] {
    let all = block.as_flattened();
    [load_8(all, 0), load_8(all, 8)]
}

#[inline]
#[target_feature(enable = "neon")]
fn satd_8x8_neon<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    let mut sum = 0;
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for x in (0..W).step_by(8) {
            let mut rows = [vreinterpretq_s16_u16(vdupq_n_u16(0)); 8];
            for ((row, a), b) in rows.iter_mut().zip(a).zip(b) {
                *row = apart(a, b, x);
            }
            sum += (2 * eight(rows) + 2) >> 2;
        }
    }
    sum
}

/// Half the sum of magnitudes of an 8x8 block's Hadamard transform. Of differences of
/// samples, a lane is at most 8160 after two of the three steps across, and the last
/// step's four sums of larger magnitudes add up to at most 32640 a lane.
#[inline]
#[target_feature(enable = "neon")]
fn eight([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> u32 {
    let ((a, b), (c, d)) = (butterfly(a, b), butterfly(c, d));
    let ((e, f), (g, h)) = (butterfly(e, f), butterfly(g, h));
    let ((a, c), (b, d)) = (butterfly(a, c), butterfly(b, d));
    let ((e, g), (f, h)) = (butterfly(e, g), butterfly(f, h));
    let ((a, e), (b, f)) = (butterfly(a, e), butterfly(b, f));
    let ((c, g), (d, h)) = (butterfly(c, g), butterfly(d, h));
    // Across: neighbours, those a pair apart, then those four apart.
    let near = |(a, b): (int16x8_t, int16x8_t)| {
        let (a, b) = trade_1(a, b);
        butterfly(a, b)
    };
    let ((a, b), (c, d), (e, f), (g, h)) = (near((a, b)), near((c, d)), near((e, f)), near((g, h)));
    let pairs = |(a, b): (int16x8_t, int16x8_t)| {
        let (a, b) = trade_2(a, b);
        butterfly(a, b)
    };
    let ((a, c), (b, d)) = (pairs((a, c)), pairs((b, d)));
    let ((e, g), (f, h)) = (pairs((e, g)), pairs((f, h)));
    let one = vaddq_u16(larger(trade_4(a, e)), larger(trade_4(b, f)));
    let two = vaddq_u16(larger(trade_4(c, g)), larger(trade_4(d, h)));
    vaddlvq_u16(vaddq_u16(one, two))
}
