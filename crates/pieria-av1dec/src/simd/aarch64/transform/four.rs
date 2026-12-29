//! Four lanes of 32 bits.

use super::*;

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn from_coefs(has: Neon, from: &[i32]) -> Four {
    let v = match from.first_chunk() {
        Some(from) => load_four(from),
        None => load_four(&first(from)),
    };
    Four(v, has)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn from_mids(has: Neon, from: &[i16]) -> Four {
    let v = match from.first_chunk() {
        Some(from) => load_half(from),
        None => load_half(&first(from)),
    };
    Four(vmovl_s16(v), has)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn rotated(a: Four, b: Four, cos: i32, sin: i32) -> (Four, Four) {
    let x = vsubq_s32(vmulq_n_s32(a.0, cos), vmulq_n_s32(b.0, sin));
    let y = vaddq_s32(vmulq_n_s32(a.0, sin), vmulq_n_s32(b.0, cos));
    (Four(round12(x), a.1), Four(round12(y), a.1))
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn scaled(a: Four, by: i32) -> Four {
    Four(round12(vmulq_n_s32(a.0, by)), a.1)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn sum_difference(a: Four, b: Four, held: Held) -> (Four, Four) {
    let (low, high) = (vdupq_n_s32(held.low), vdupq_n_s32(held.high));
    let hold = |v| Four(vminq_s32(vmaxq_s32(v, low), high), a.1);
    (hold(vaddq_s32(a.0, b.0)), hold(vsubq_s32(a.0, b.0)))
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn negated(a: Four) -> Four {
    Four(vnegq_s32(a.0), a.1)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shifted(a: Four, by: u32) -> Four {
    Four(vshlq_s32(a.0, vdupq_n_s32(by as i32)), a.1)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn adst4(t: [Four; 4]) -> [Four; 4] {
    let [s1, s2, s3, s4] = SINPI;
    let ([a, b, c, d], has) = (t.map(|t| t.0), t[0].1);
    let sum = |x, y, z| vaddq_s32(vaddq_s32(x, y), z);
    let x0 = sum(vmulq_n_s32(a, s1), vmulq_n_s32(c, s4), vmulq_n_s32(d, s2));
    let x1 = sum(vmulq_n_s32(a, s2), vmulq_n_s32(c, -s1), vmulq_n_s32(d, -s4));
    let x2 = vmulq_n_s32(vaddq_s32(vsubq_s32(a, c), d), s3);
    let x3 = vmulq_n_s32(b, s3);
    [
        vaddq_s32(x0, x3),
        vaddq_s32(x1, x3),
        x2,
        vsubq_s32(vaddq_s32(x0, x1), x3),
    ]
    .map(|x| Four(round12(x), has))
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn put_mids(t: &[Four], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
    let half = vdupq_n_s32((1 << shift) >> 1);
    let down = vdupq_n_s32(-(shift as i32));
    let w = t.len();
    // The values of four places of the rows, turned into four rows.
    for to in (0..w).step_by(4) {
        let mut block = [vdup_n_s16(0); 4];
        for (k, block) in block.iter_mut().enumerate().take(w - to) {
            let from = if reversed { w - 1 - to - k } else { to + k };
            let t = t.get(from).map_or(vdupq_n_s32(0), |t| t.0);
            // Held to 16 bits.
            *block = vqmovn_s32(vshlq_s32(vaddq_s32(t, half), down));
        }
        let [a, b, c, d] = block;
        let pairs = |x, y| [vtrn1_s16(x, y), vtrn2_s16(x, y)].map(|v| vreinterpret_s32_s16(v));
        let ([ab, ab_odd], [cd, cd_odd]) = (pairs(a, b), pairs(c, d));
        let rows = [
            vtrn1_s32(ab, cd),
            vtrn1_s32(ab_odd, cd_odd),
            vtrn2_s32(ab, cd),
            vtrn2_s32(ab_odd, cd_odd),
        ];
        for (row, values) in mids.chunks_mut(stride).zip(rows) {
            let row = row.get_mut(to..).unwrap_or_default();
            if let Some(row) = row.first_chunk_mut::<4>() {
                store_half(row, vreinterpret_s16_s32(values));
            }
        }
    }
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn add_to<T: Sample>(a: Four, samples: &mut [T], max: u16) {
    // The largest residual, of 28 bits, is held to 16, and still leaves the sum past any
    // sample, or below 0.
    let v = vqmovn_s32(vshrq_n_s32::<4>(vaddq_s32(a.0, vdupq_n_s32(8))));
    let some = samples.len().min(4);
    let samples = samples.get_mut(..some).unwrap_or_default();
    add_residual(samples, vcombine_s16(v, v), max);
}
