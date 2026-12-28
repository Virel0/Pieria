//! The sums and squares of the CDEF direction process (7.15.2) with NEON.

use std::arch::aarch64::{
    int16x8_t, int32x4_t, vaddq_s16, vaddq_s32, vdupq_n_s16, vdupq_n_s32, vextq_s16, vget_low_s16,
    vld1q_s16, vld1q_s32, vld1q_u8, vmlal_high_s16, vmlal_s16, vmull_high_s16, vmull_s16,
    vmulq_s32, vpaddq_s32, vqtbl1q_u8, vreinterpretq_s16_u8, vreinterpretq_s16_u64,
    vreinterpretq_u8_s16, vreinterpretq_u32_s16, vreinterpretq_u64_u32, vst1q_s32, vtrn1q_s16,
    vtrn1q_u32, vtrn1q_u64, vtrn2q_s16, vtrn2q_u32, vtrn2q_u64,
};

/// Eight rows turned into the eight columns.
#[inline]
#[target_feature(enable = "neon")]
fn transposed([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    // Pairs of rows by turns, then pairs of those, then halves.
    let two = |x, y| [vtrn1q_s16(x, y), vtrn2q_s16(x, y)].map(|v| vreinterpretq_u32_s16(v));
    let ([ab, ab1], [cd, cd1]) = (two(a, b), two(c, d));
    let ([ef, ef1], [gh, gh1]) = (two(e, f), two(g, h));
    let four = |x, y| [vtrn1q_u32(x, y), vtrn2q_u32(x, y)].map(|v| vreinterpretq_u64_u32(v));
    let ([p0, p2], [p1, p3]) = (four(ab, cd), four(ab1, cd1));
    let ([q0, q2], [q1, q3]) = (four(ef, gh), four(ef1, gh1));
    let whole = |x, y| [vtrn1q_u64(x, y), vtrn2q_u64(x, y)].map(|v| vreinterpretq_s16_u64(v));
    let ([r0, r4], [r1, r5]) = (whole(p0, q0), whole(p1, q1));
    let ([r2, r6], [r3, r7]) = (whole(p2, q2), whole(p3, q3));
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

/// Four numbers of 32 bits in a register.
#[inline]
#[target_feature(enable = "neon")]
fn four(of: [i32; 4]) -> int32x4_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_s32(of.as_ptr()) }
}

/// Where the bytes of the lanes `lanes` names lie, in that order; no byte for those past the
/// seventh.
const fn places(lanes: [u8; 8]) -> [u8; 16] {
    let mut bytes = [0xFF; 16];
    let mut i = 0;
    while i < 8 {
        if lanes[i] < 8 {
            bytes[2 * i] = 2 * lanes[i];
            bytes[2 * i + 1] = 2 * lanes[i] + 1;
        }
        i += 1;
    }
    bytes
}

/// The lanes of `v` whose bytes `places` names, 0 where it names none.
#[inline]
#[target_feature(enable = "neon")]
fn picked(v: int16x8_t, places: &[u8; 16]) -> int16x8_t {
    // SAFETY: the array holds the 16 bytes read.
    let places = unsafe { vld1q_u8(places.as_ptr()) };
    vreinterpretq_s16_u8(vqtbl1q_u8(vreinterpretq_u8_s16(v), places))
}

/// The squares of the sums `low` and `high` of a direction's lines, those as many samples long
/// together, by `weights`: `high` has them from the last line on. Four parts of a sum.
#[inline]
#[target_feature(enable = "neon")]
fn squares(low: int16x8_t, high: int16x8_t, first: [i32; 4], second: [i32; 4]) -> int32x4_t {
    let (l, h) = (vget_low_s16(low), vget_low_s16(high));
    let a = vmlal_s16(vmull_s16(l, l), h, h);
    let b = vmlal_high_s16(vmull_high_s16(low, low), high, high);
    vaddq_s32(vmulq_s32(a, four(first)), vmulq_s32(b, four(second)))
}

/// The cost of the lines that go a sample across with each row down, in four parts.
#[inline]
#[target_feature(enable = "neon")]
fn diagonal([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> int32x4_t {
    let zero = vdupq_n_s16(0);
    // Each row a lane further: what stays within eight lanes, and what leaves them.
    macro_rules! moved {
        ($($row:ident $kept:literal),*) => {{
            let (mut low, mut high) = (a, zero);
            $(
                low = vaddq_s16(low, vextq_s16::<$kept>(zero, $row));
                high = vaddq_s16(high, vextq_s16::<$kept>($row, zero));
            )*
            (low, high)
        }};
    }
    let (low, high) = moved!(b 7, c 6, d 5, e 4, f 3, g 2, h 1);
    // The last of `high` is no line, and 0.
    let high = picked(high, const { &places([6, 5, 4, 3, 2, 1, 0, 7]) });
    squares(low, high, [840, 420, 280, 210], [168, 140, 120, 105])
}

/// The cost of the lines that go a sample across with every two rows down, whose sums `pairs`
/// has, in four parts.
#[inline]
#[target_feature(enable = "neon")]
fn between([a, b, c, d]: [int16x8_t; 4]) -> int32x4_t {
    let zero = vdupq_n_s16(0);
    let low = vaddq_s16(
        vaddq_s16(a, vextq_s16::<7>(zero, b)),
        vaddq_s16(vextq_s16::<6>(zero, c), vextq_s16::<5>(zero, d)),
    );
    let high = vaddq_s16(
        vextq_s16::<7>(b, zero),
        vaddq_s16(vextq_s16::<6>(c, zero), vextq_s16::<5>(d, zero)),
    );
    let high = picked(high, const { &places([2, 1, 0, 8, 8, 8, 8, 8]) });
    squares(low, high, [420, 210, 140, 105], [105; 4])
}

/// The cost of the columns, whose sums in pairs of rows `pairs` has, in four parts.
#[inline]
#[target_feature(enable = "neon")]
fn columns([a, b, c, d]: [int16x8_t; 4]) -> int32x4_t {
    let sums = vaddq_s16(vaddq_s16(a, b), vaddq_s16(c, d));
    let low = vget_low_s16(sums);
    let squares = vpaddq_s32(vmull_s16(low, low), vmull_high_s16(sums, sums));
    vmulq_s32(squares, vdupq_n_s32(105))
}

/// [`super::super::cdef::costs`] with NEON.
///
/// The directions are one another's in a block turned over: with its rows from the last to the
/// first, `cost[0]` is `cost[4]` and `cost[7]` is `cost[5]`; with rows for columns, `cost[7]`,
/// `cost[5]` and `cost[6]` are `cost[1]`, `cost[3]` and `cost[2]`.
#[target_feature(enable = "neon")]
pub(in super::super) fn costs(rows: &[[i16; 8]; 8]) -> [i32; 8] {
    // SAFETY: each array holds the 16 bytes read.
    let rows = rows
        .each_ref()
        .map(|row| unsafe { vld1q_s16(row.as_ptr()) });
    let pairs = |[a, b, c, d, e, f, g, h]: [int16x8_t; 8]| {
        [
            vaddq_s16(a, b),
            vaddq_s16(c, d),
            vaddq_s16(e, f),
            vaddq_s16(g, h),
        ]
    };
    let reversed = |[a, b, c, d]: [int16x8_t; 4]| [d, c, b, a];
    let [a, b, c, d, e, f, g, h] = rows;
    let (down, across) = (pairs(rows), pairs(transposed(rows)));
    let sum = |a, b, c, d| vpaddq_s32(vpaddq_s32(a, b), vpaddq_s32(c, d));
    let first = sum(
        diagonal(rows),
        between(across),
        columns(across),
        between(reversed(across)),
    );
    let last = sum(
        diagonal([h, g, f, e, d, c, b, a]),
        between(reversed(down)),
        columns(down),
        between(down),
    );
    let mut costs = [0; 8];
    let (low, high) = costs.split_at_mut(4);
    for (to, from) in [(low, first), (high, last)] {
        if let Some(to) = to.first_chunk_mut::<4>() {
            // SAFETY: the array holds the 16 bytes written.
            unsafe { vst1q_s32(to.as_mut_ptr(), from) };
        }
    }
    costs
}
