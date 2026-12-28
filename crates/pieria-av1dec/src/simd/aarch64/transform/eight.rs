//! Eight lanes of 16 bits, which every value fits in.

use super::*;

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn from_coefs(has: Neon, from: &[i32]) -> Eight {
    let from = first::<i32, 8>(from);
    let [low, high] =
        [from.first_chunk(), from.last_chunk()].map(|half| half.copied().unwrap_or_default());
    let both = [load_four(&low), load_four(&high)].map(|half| vmovn_s32(half));
    Eight(vcombine_s16(both[0], both[1]), has)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn from_mids(has: Neon, from: &[i16]) -> Eight {
    let v = match from.first_chunk() {
        Some(from) => load_eight(from),
        None => load_eight(&first(from)),
    };
    Eight(v, has)
}

/// `Round2( a * x + b * y, 12 )` of each lane, as 16 bits.
#[inline]
#[target_feature(enable = "neon")]
fn products(a: int16x8_t, x: i32, b: int16x8_t, y: i32) -> int16x8_t {
    let (x, y) = (x as i16, y as i16);
    let low = vmlal_n_s16(vmull_n_s16(vget_low_s16(a), x), vget_low_s16(b), y);
    let high = vmlal_n_s16(vmull_n_s16(vget_high_s16(a), x), vget_high_s16(b), y);
    vcombine_s16(vrshrn_n_s32::<12>(low), vrshrn_n_s32::<12>(high))
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn rotated(a: Eight, b: Eight, cos: i32, sin: i32) -> (Eight, Eight) {
    (
        Eight(products(a.0, cos, b.0, -sin), a.1),
        Eight(products(a.0, sin, b.0, cos), a.1),
    )
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn scaled(a: Eight, by: i32) -> Eight {
    let by = by as i16;
    let low = vrshrn_n_s32::<12>(vmull_n_s16(vget_low_s16(a.0), by));
    let high = vrshrn_n_s32::<12>(vmull_n_s16(vget_high_s16(a.0), by));
    Eight(vcombine_s16(low, high), a.1)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn sum_difference(a: Eight, b: Eight, _: Held) -> (Eight, Eight) {
    (
        Eight(vqaddq_s16(a.0, b.0), a.1),
        Eight(vqsubq_s16(a.0, b.0), a.1),
    )
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn negated(a: Eight) -> Eight {
    Eight(vnegq_s16(a.0), a.1)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shifted(a: Eight, by: u32) -> Eight {
    Eight(vshlq_s16(a.0, vdupq_n_s16(by as i16)), a.1)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn adst4(t: [Eight; 4]) -> [Eight; 4] {
    let [s1, s2, s3, s4] = SINPI;
    let ([a, b, c, d], has) = (t.map(|t| t.0), t[0].1);
    // Each result is a sum of the four entries through these factors.
    [
        [s1, s3, s4, s2],
        [s2, s3, -s1, -s4],
        [s3, 0, -s3, s3],
        [s1 + s2, -s3, s4 - s1, s2 - s4],
    ]
    .map(|factors| {
        let [of_a, of_b, of_c, of_d] = factors.map(|f| f as i16);
        let half = |a, b, c, d| {
            let sum = vmlal_n_s16(vmull_n_s16(a, of_a), b, of_b);
            vrshrn_n_s32::<12>(vmlal_n_s16(vmlal_n_s16(sum, c, of_c), d, of_d))
        };
        let low = half(
            vget_low_s16(a),
            vget_low_s16(b),
            vget_low_s16(c),
            vget_low_s16(d),
        );
        let high = half(
            vget_high_s16(a),
            vget_high_s16(b),
            vget_high_s16(c),
            vget_high_s16(d),
        );
        Eight(vcombine_s16(low, high), has)
    })
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn put_mids(t: &[Eight], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
    let half = vdupq_n_s16(((1 << shift) >> 1) as i16);
    let down = vdupq_n_s16(-(shift as i16));
    let w = t.len();
    // The values of eight places of the rows, turned into eight rows.
    for to in (0..w).step_by(8) {
        let mut block = [vdupq_n_s16(0); 8];
        for (k, block) in block.iter_mut().enumerate().take(w - to) {
            let from = if reversed { w - 1 - to - k } else { to + k };
            let t = t.get(from).map_or(vdupq_n_s16(0), |t| t.0);
            *block = vshlq_s16(vaddq_s16(t, half), down);
        }
        for (row, values) in mids.chunks_mut(stride).zip(transposed(block)) {
            let row = row.get_mut(to..).unwrap_or_default();
            if let Some(row) = row.first_chunk_mut::<8>() {
                store_eight(row, values);
            } else if let Some(row) = row.first_chunk_mut::<4>() {
                store_half(row, vget_low_s16(values));
            }
        }
    }
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn add_to<T: Sample>(a: Eight, samples: &mut [T], max: u16) {
    // A sample of up to 10 bits and a residual of 12: 16 bits hold the sum.
    let v = vshrq_n_s16::<4>(vaddq_s16(a.0, vdupq_n_s16(8)));
    add_residual(samples, v, max);
}
