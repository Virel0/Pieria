//! Eight lanes of 16 bits, which every value fits in.

use super::*;

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_coefs(has: Sse41, from: &[i32]) -> Eight {
    let [low, high] = if let Some(from) = from.first_chunk::<8>() {
        [from.first_chunk(), from.last_chunk()].map(|half| half.copied().unwrap_or_default())
    } else {
        let from = first::<i32, 8>(from);
        [from.first_chunk(), from.last_chunk()].map(|half| half.copied().unwrap_or_default())
    };
    Eight(_mm_packs_epi32(load_four(&low), load_four(&high)), has)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_mids(has: Sse41, from: &[i16]) -> Eight {
    let v = match from.first_chunk() {
        Some(from) => load_eight(from),
        None => load_eight(&first(from)),
    };
    Eight(v, has)
}

/// `a` and `b` by turns through `factors`, in two halves, rounded.
#[inline]
#[target_feature(enable = "sse4.1")]
fn products([low, high]: [__m128i; 2], factors: __m128i) -> __m128i {
    let low = round12(_mm_madd_epi16(low, factors));
    let high = round12(_mm_madd_epi16(high, factors));
    _mm_packs_epi32(low, high)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn rotated(a: Eight, b: Eight, cos: i32, sin: i32) -> (Eight, Eight) {
    let both = [_mm_unpacklo_epi16(a.0, b.0), _mm_unpackhi_epi16(a.0, b.0)];
    (
        Eight(products(both, pair(cos, -sin)), a.1),
        Eight(products(both, pair(sin, cos)), a.1),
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
        return Eight(part, a.1);
    }
    let whole = _mm_mullo_epi16(a.0, _mm_set1_epi16(whole as i16));
    Eight(_mm_add_epi16(part, whole), a.1)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sum_difference(a: Eight, b: Eight, _: Held) -> (Eight, Eight) {
    (
        Eight(_mm_adds_epi16(a.0, b.0), a.1),
        Eight(_mm_subs_epi16(a.0, b.0), a.1),
    )
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn negated(a: Eight) -> Eight {
    Eight(_mm_sub_epi16(zero(), a.0), a.1)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted(a: Eight, by: u32) -> Eight {
    Eight(_mm_sll_epi16(a.0, _mm_cvtsi32_si128(by as i32)), a.1)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn adst4(t: [Eight; 4]) -> [Eight; 4] {
    let [s1, s2, s3, s4] = SINPI;
    let ([a, b, c, d], has) = (t.map(|t| t.0), t[0].1);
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
        Eight(_mm_packs_epi32(half(ab, cd), half(ab_high, cd_high)), has)
    })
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
            let t = t.get(from).map_or(zero(), |t| t.0);
            *block = _mm_sra_epi16(_mm_add_epi16(t, half), shift);
        }
        for (row, values) in mids.chunks_mut(stride).zip(transposed(block)) {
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
