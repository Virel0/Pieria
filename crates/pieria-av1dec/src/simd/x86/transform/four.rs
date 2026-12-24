//! Four lanes of 32 bits.

use super::*;

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_coefs(has: Sse41, from: &[i32]) -> Four {
    let v = match from.first_chunk() {
        Some(from) => load_four(from),
        None => load_four(&first(from)),
    };
    Four(v, has)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_mids(has: Sse41, from: &[i16]) -> Four {
    let v = match from.first_chunk() {
        Some(from) => load_half(from),
        None => load_half(&first(from)),
    };
    Four(_mm_cvtepi16_epi32(v), has)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn times(a: __m128i, by: i32) -> __m128i {
    _mm_mullo_epi32(a, _mm_set1_epi32(by))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn rotated(a: Four, b: Four, cos: i32, sin: i32) -> (Four, Four) {
    let x = _mm_sub_epi32(times(a.0, cos), times(b.0, sin));
    let y = _mm_add_epi32(times(a.0, sin), times(b.0, cos));
    (Four(round12(x), a.1), Four(round12(y), a.1))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn scaled(a: Four, by: i32) -> Four {
    Four(round12(times(a.0, by)), a.1)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sum_difference(a: Four, b: Four, held: Held) -> (Four, Four) {
    let (low, high) = (_mm_set1_epi32(held.low), _mm_set1_epi32(held.high));
    let hold = |v| Four(_mm_min_epi32(_mm_max_epi32(v, low), high), a.1);
    (hold(_mm_add_epi32(a.0, b.0)), hold(_mm_sub_epi32(a.0, b.0)))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn negated(a: Four) -> Four {
    Four(_mm_sub_epi32(zero(), a.0), a.1)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted(a: Four, by: u32) -> Four {
    Four(_mm_sll_epi32(a.0, _mm_cvtsi32_si128(by as i32)), a.1)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn adst4(t: [Four; 4]) -> [Four; 4] {
    let [s1, s2, s3, s4] = SINPI;
    let ([a, b, c, d], has) = (t.map(|t| t.0), t[0].1);
    let sum = |x, y, z| _mm_add_epi32(_mm_add_epi32(x, y), z);
    let x0 = sum(times(a, s1), times(c, s4), times(d, s2));
    let x1 = sum(times(a, s2), times(c, -s1), times(d, -s4));
    let x2 = times(_mm_add_epi32(_mm_sub_epi32(a, c), d), s3);
    let x3 = times(b, s3);
    [
        _mm_add_epi32(x0, x3),
        _mm_add_epi32(x1, x3),
        x2,
        _mm_sub_epi32(_mm_add_epi32(x0, x1), x3),
    ]
    .map(|x| Four(round12(x), has))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn put_mids(t: &[Four], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
    let half = _mm_set1_epi32((1 << shift) >> 1);
    let shift = _mm_cvtsi32_si128(shift as i32);
    let w = t.len();
    // The values of four places of the rows, turned into four rows.
    for to in (0..w).step_by(4) {
        let mut block = [zero(); 4];
        for (k, block) in block.iter_mut().enumerate().take(w - to) {
            let from = if reversed { w - 1 - to - k } else { to + k };
            let t = t.get(from).map_or(zero(), |t| t.0);
            *block = _mm_sra_epi32(_mm_add_epi32(t, half), shift);
        }
        // Held to 16 bits.
        let [a, b, c, d] = block;
        let (ab, cd) = (_mm_packs_epi32(a, b), _mm_packs_epi32(c, d));
        let (even, odd) = (_mm_unpacklo_epi16(ab, cd), _mm_unpackhi_epi16(ab, cd));
        let (low, high) = (_mm_unpacklo_epi16(even, odd), _mm_unpackhi_epi16(even, odd));
        let rows = [
            low,
            _mm_unpackhi_epi64(low, low),
            high,
            _mm_unpackhi_epi64(high, high),
        ];
        for (row, values) in mids.chunks_mut(stride).zip(rows) {
            let row = row.get_mut(to..).unwrap_or_default();
            if let Some(row) = row.first_chunk_mut::<4>() {
                store_half(row, values);
            }
        }
    }
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn add_to<T: Sample>(a: Four, samples: &mut [T], max: u16) {
    // The largest residual, of 28 bits, is held to 16, and still leaves the sum past any
    // sample, or below 0.
    let v = _mm_srai_epi32::<4>(_mm_add_epi32(a.0, _mm_set1_epi32(8)));
    add_some::<T, 4>(samples, _mm_packs_epi32(v, v), max);
}
