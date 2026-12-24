//! Eight lanes of 16 bits, which every value fits in.

use super::*;

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_coefs(from: &[i32]) -> Eight {
    let [low, high] = if let Some(from) = from.first_chunk::<8>() {
        [from.first_chunk(), from.last_chunk()].map(|half| half.copied().unwrap_or_default())
    } else {
        let from = first::<i32, 8>(from);
        [from.first_chunk(), from.last_chunk()].map(|half| half.copied().unwrap_or_default())
    };
    Eight(_mm_packs_epi32(load_four(&low), load_four(&high)))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_mids(from: &[i16]) -> Eight {
    Eight(match from.first_chunk() {
        Some(from) => load_eight(from),
        None => load_eight(&first(from)),
    })
}

/// `a` and `b` by turns through `factors`, in two halves, rounded.
#[inline]
#[target_feature(enable = "sse4.1")]
fn products([low, high]: [__m128i; 2], factors: __m128i) -> Eight {
    let low = round12(_mm_madd_epi16(low, factors));
    let high = round12(_mm_madd_epi16(high, factors));
    Eight(_mm_packs_epi32(low, high))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn rotated(a: Eight, b: Eight, cos: i32, sin: i32) -> (Eight, Eight) {
    let both = [_mm_unpacklo_epi16(a.0, b.0), _mm_unpackhi_epi16(a.0, b.0)];
    (
        products(both, pair(cos, -sin)),
        products(both, pair(sin, cos)),
    )
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn scaled(a: Eight, by: i32) -> Eight {
    // The instruction gives `Round2( x * y, 15 )` for a `y` of 16 bits. Whole times 4096
    // come out of the rounding as they are.
    let whole = if (-4096..4096).contains(&by) {
        0
    } else {
        (by + 2048) >> 12
    };
    let rest = _mm_set1_epi16(((by - (whole << 12)) << 3) as i16);
    let part = _mm_mulhrs_epi16(a.0, rest);
    if whole == 0 {
        return Eight(part);
    }
    Eight(_mm_add_epi16(
        part,
        _mm_mullo_epi16(a.0, _mm_set1_epi16(whole as i16)),
    ))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sum_difference(a: Eight, b: Eight, _: Held) -> (Eight, Eight) {
    (
        Eight(_mm_adds_epi16(a.0, b.0)),
        Eight(_mm_subs_epi16(a.0, b.0)),
    )
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn negated(a: Eight) -> Eight {
    Eight(_mm_sub_epi16(zero(), a.0))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted(a: Eight, by: u32) -> Eight {
    Eight(_mm_sll_epi16(a.0, _mm_cvtsi32_si128(by as i32)))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn adst4(t: [Eight; 4]) -> [Eight; 4] {
    let [s1, s2, s3, s4] = SINPI;
    let [a, b, c, d] = t.map(|t| t.0);
    // Each result is a sum of the four entries through these factors.
    let both = |x, y| [_mm_unpacklo_epi16(x, y), _mm_unpackhi_epi16(x, y)];
    let ([ab, ab_high], [cd, cd_high]) = (both(a, b), both(c, d));
    [
        [s1, s3, s4, s2],
        [s2, s3, -s1, -s4],
        [s3, 0, -s3, s3],
        [s1 + s2, -s3, s4 - s1, s2 - s4],
    ]
    .map(|[of_a, of_b, of_c, of_d]| {
        let (first, second) = (pair(of_a, of_b), pair(of_c, of_d));
        let half = |ab, cd| {
            let sum = _mm_add_epi32(_mm_madd_epi16(ab, first), _mm_madd_epi16(cd, second));
            round12(sum)
        };
        Eight(_mm_packs_epi32(half(ab, cd), half(ab_high, cd_high)))
    })
}

/// Eight rows turned into the eight columns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn transpose([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let two = |x, y| [_mm_unpacklo_epi16(x, y), _mm_unpackhi_epi16(x, y)];
    let ([ae, ae1], [bf, bf1]) = (two(a, e), two(b, f));
    let ([cg, cg1], [dh, dh1]) = (two(c, g), two(d, h));
    let ([p0, p1], [q0, q1]) = (two(ae, cg), two(bf, dh));
    let ([p2, p3], [q2, q3]) = (two(ae1, cg1), two(bf1, dh1));
    let ([r0, r1], [r2, r3]) = (two(p0, q0), two(p1, q1));
    let ([r4, r5], [r6, r7]) = (two(p2, q2), two(p3, q3));
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn put_mids(t: &[Eight], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
    let half = _mm_set1_epi16(((1 << shift) >> 1) as i16);
    let shift = _mm_cvtsi32_si128(shift as i32);
    let w = t.len();
    // The values of eight places of the rows, turned into eight rows.
    for to in (0..w).step_by(8) {
        let mut block = [zero(); 8];
        for (k, block) in block.iter_mut().enumerate().take(w - to) {
            let from = if reversed { w - 1 - to - k } else { to + k };
            let t = t.get(from).copied().unwrap_or_default();
            *block = _mm_sra_epi16(_mm_add_epi16(t.0, half), shift);
        }
        for (row, values) in mids.chunks_mut(stride).zip(transpose(block)) {
            let row = row.get_mut(to..).unwrap_or_default();
            if let Some(row) = row.first_chunk_mut::<8>() {
                store_eight(row, values);
            } else if let Some(row) = row.first_chunk_mut::<4>() {
                store_half(row, values);
            }
        }
    }
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn add_to<T: Sample>(a: Eight, samples: &mut [T], max: u16) {
    // A sample of up to 10 bits and a residual of 12: 16 bits hold the sum.
    let v = _mm_srai_epi16::<4>(_mm_add_epi16(a.0, _mm_set1_epi16(8)));
    if samples.len() == 4 {
        return add_some::<T, 4>(samples, v, max);
    }
    add_some::<T, 8>(samples, v, max);
}
