//! The deblocking filter on an edge's sixteen lines at once, with SSE4.1, in bytes but for the
//! strong filter's sums: the arithmetic of `pieria-h264`'s own.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_adds_epu8, _mm_and_si128, _mm_andnot_si128,
    _mm_avg_epu8, _mm_blendv_epi8, _mm_cmpeq_epi8, _mm_cmpgt_epi8, _mm_loadu_si128, _mm_max_epu8,
    _mm_min_epu8, _mm_movemask_epi8, _mm_or_si128, _mm_packus_epi16, _mm_set1_epi8, _mm_set1_epi16,
    _mm_setzero_si128, _mm_slli_epi16, _mm_srli_epi16, _mm_storeu_si128, _mm_sub_epi8,
    _mm_subs_epu8, _mm_unpackhi_epi8, _mm_unpacklo_epi8, _mm_xor_si128,
};

use super::load_16;
use crate::deblock::Edge;

/// [`crate::simd::luma_down`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn luma_down(lines: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    checked!(luma_down_sse41(lines, e))
}

/// [`crate::simd::luma_across`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn luma_across(lines: &mut [[u8; 8]; 16], e: &Edge) -> bool {
    checked!(luma_across_sse41(lines, e))
}

/// [`crate::simd::chroma_down`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn chroma_down(lines: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    checked!(chroma_down_sse41(lines, e))
}

/// [`crate::simd::chroma_across`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn chroma_across(lines: &mut [[u8; 4]; 16], e: &Edge) -> bool {
    checked!(chroma_across_sse41(lines, e))
}

#[target_feature(enable = "sse4.1")]
fn luma_down_sse41(lines: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    let Some(out) = luma(load(lines), e) else {
        return false;
    };
    store(lines, out);
    true
}

/// The lines in sixteen bytes two by two, turned into places across the edge and back.
#[target_feature(enable = "sse4.1")]
fn luma_across_sse41(lines: &mut [[u8; 8]; 16], e: &Edge) -> bool {
    let (rows, _) = lines.as_flattened_mut().as_chunks_mut::<16>();
    let Some(rows) = rows.first_chunk_mut::<8>() else {
        return false;
    };
    let Some(out) = luma(mixed(mixed(mixed(mixed(load(rows))))), e) else {
        return false;
    };
    store(rows, mixed(mixed(mixed(out))));
    true
}

#[target_feature(enable = "sse4.1")]
fn chroma_down_sse41(lines: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    let Some(out) = chroma(load(lines), e) else {
        return false;
    };
    store(lines, out);
    true
}

/// As for luma, the lines four by four.
#[target_feature(enable = "sse4.1")]
fn chroma_across_sse41(lines: &mut [[u8; 4]; 16], e: &Edge) -> bool {
    let (rows, _) = lines.as_flattened_mut().as_chunks_mut::<16>();
    let Some(rows) = rows.first_chunk_mut::<4>() else {
        return false;
    };
    let Some(out) = chroma(mixed(mixed(mixed(mixed(load(rows))))), e) else {
        return false;
    };
    store(rows, mixed(mixed(out)));
    true
}

/// The bytes of the first half of the registers and of the second in turn. Among `2^n` bytes the
/// one at `i` goes to `i` with its `n` bits rotated up by one, so that as many times as a line's
/// number has bits put the lines' first bytes together, then their second ones and so on, and as
/// many as a place's number has put them back.
#[inline]
#[target_feature(enable = "sse4.1")]
fn mixed<const N: usize>(v: [__m128i; N]) -> [__m128i; N] {
    let mut out = v;
    let (first, second) = v.split_at(N / 2);
    for (out, (&a, &b)) in out
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(first.iter().zip(second))
    {
        *out = [_mm_unpacklo_epi8(a, b), _mm_unpackhi_epi8(a, b)];
    }
    out
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load<const N: usize>(rows: &[[u8; 16]; N]) -> [__m128i; N] {
    let mut out = [_mm_setzero_si128(); N];
    for (out, row) in out.iter_mut().zip(rows) {
        *out = load_16(row, 0);
    }
    out
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn store<const N: usize>(rows: &mut [[u8; 16]; N], v: [__m128i; N]) {
    for (row, v) in rows.iter_mut().zip(v) {
        // SAFETY: the array holds the 16 bytes written.
        unsafe { _mm_storeu_si128(row.as_mut_ptr().cast::<__m128i>(), v) };
    }
}

/// `|a − b|` in each lane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn apart(a: __m128i, b: __m128i) -> __m128i {
    _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a))
}

/// All ones in each lane where `|a − b| < t`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn closer(a: __m128i, b: __m128i, t: __m128i) -> __m128i {
    let none = _mm_cmpeq_epi8(_mm_subs_epu8(t, apart(a, b)), _mm_setzero_si128());
    _mm_xor_si128(none, _mm_set1_epi8(-1))
}

/// Which lanes are filtered (8-468); `None` for none. The two differences β bounds are taken as
/// their larger.
#[inline]
#[target_feature(enable = "sse4.1")]
fn filtered([p1, p0, q0, q1]: [__m128i; 4], e: &Edge, tc0: __m128i) -> Option<__m128i> {
    let [alpha, beta] = [e.alpha, e.beta].map(|t| _mm_set1_epi8(t as i8));
    let within = _mm_subs_epu8(beta, _mm_max_epu8(apart(p1, p0), apart(q1, q0)));
    let room = _mm_min_epu8(_mm_subs_epu8(alpha, apart(p0, q0)), within);
    let far = _mm_cmpeq_epi8(room, _mm_setzero_si128());
    let on = _mm_andnot_si128(far, _mm_cmpgt_epi8(tc0, _mm_set1_epi8(-1)));
    (_mm_movemask_epi8(on) != 0).then_some(on)
}

/// Each lane's tC0.
#[inline]
#[target_feature(enable = "sse4.1")]
fn tc0(e: &Edge) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(e.tc0.as_ptr().cast::<__m128i>()) }
}

/// Half of each lane, rounded down.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halved(v: __m128i) -> __m128i {
    _mm_and_si128(_mm_srli_epi16::<1>(v), _mm_set1_epi8(0x7F))
}

/// The mean of each lane, rounded down.
#[inline]
#[target_feature(enable = "sse4.1")]
fn mean_down(a: __m128i, b: __m128i) -> __m128i {
    let low = _mm_and_si128(_mm_xor_si128(a, b), _mm_set1_epi8(1));
    _mm_sub_epi8(_mm_avg_epu8(a, b), low)
}

/// p0 and q0 below strength 4 (8-470 to 8-473, 8-477): moved towards each other by
/// `Δ = (4 (q0 − p0) + (p1 − q1) + 4) >> 3`, held to ±`tc`, which is 0 in lanes that stay.
///
/// With `~x` for `255 − x`: `(p1 − q1) >> 2` is `g − 64`, `g` being half of the rounded mean of p1
/// and `~q1`; and `q0 − p0` is `q0 + ~p0 − 255`, twice `h` and its low bit `l`. So Δ is `h + ((l +
/// g) >> 1) − 159`. How far it is above 0 and how far below are taken apart, by saturating bytes
/// and held to `tc`, which is far under where the sum saturates.
#[inline]
#[target_feature(enable = "sse4.1")]
fn step([p1, p0, q0, q1]: [__m128i; 4], tc: __m128i) -> [__m128i; 2] {
    let ones = _mm_set1_epi8(-1);
    let g = halved(_mm_avg_epu8(p1, _mm_xor_si128(q1, ones)));
    let not_p0 = _mm_xor_si128(p0, ones);
    let l = _mm_and_si128(_mm_xor_si128(q0, not_p0), _mm_set1_epi8(1));
    let h = mean_down(q0, not_p0);
    let m = halved(_mm_add_epi8(l, g));
    let middle = _mm_set1_epi8(159u8 as i8);
    let up = _mm_min_epu8(_mm_subs_epu8(_mm_adds_epu8(h, m), middle), tc);
    let down = _mm_min_epu8(_mm_subs_epu8(_mm_subs_epu8(middle, h), m), tc);
    [
        _mm_subs_epu8(_mm_adds_epu8(p0, up), down),
        _mm_adds_epu8(_mm_subs_epu8(q0, up), down),
    ]
}

/// p1 or q1 below strength 4 (8-479, 8-480): the mean of p2 and `middle`, that of p0 and q0, held
/// to ±`t` from p1.
#[inline]
#[target_feature(enable = "sse4.1")]
fn towards(p2: __m128i, p1: __m128i, middle: __m128i, t: __m128i) -> __m128i {
    let least = _mm_max_epu8(mean_down(p2, middle), _mm_subs_epu8(p1, t));
    _mm_min_epu8(least, _mm_adds_epu8(p1, t))
}

/// A luma edge filtered: p3 to q3; `None` where nothing changes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn luma(v: [__m128i; 8], e: &Edge) -> Option<[__m128i; 8]> {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let tc0 = tc0(e);
    let on = filtered([p1, p0, q0, q1], e, tc0)?;
    let beta = _mm_set1_epi8(e.beta as i8);
    let ap = _mm_and_si128(closer(p2, p0, beta), on);
    let aq = _mm_and_si128(closer(q2, q0, beta), on);
    if !e.strong {
        // tC is tC0 and one for each of ap and aq (8-469), whose ones are −1.
        let tc = _mm_and_si128(_mm_sub_epi8(_mm_sub_epi8(tc0, ap), aq), on);
        let [n0, m0] = step([p1, p0, q0, q1], tc);
        let middle = _mm_avg_epu8(p0, q0);
        let n1 = towards(p2, p1, middle, _mm_and_si128(tc0, ap));
        let m1 = towards(q2, q1, middle, _mm_and_si128(tc0, aq));
        return Some([p3, p2, n1, n0, m0, m1, q2, q3]);
    }
    let near = closer(p0, q0, _mm_set1_epi8(((e.alpha >> 2) + 2) as i8));
    let [n0, n1, n2] = strong([p3, p2, p1, p0, q0, q1], _mm_and_si128(ap, near));
    let [m0, m1, m2] = strong([q3, q2, q1, q0, p0, p1], _mm_and_si128(aq, near));
    let pick = |new, old| _mm_blendv_epi8(old, new, on);
    Some([
        p3,
        pick(n2, p2),
        pick(n1, p1),
        pick(n0, p0),
        pick(m0, q0),
        pick(m1, q1),
        pick(m2, q2),
        q3,
    ])
}

/// p0, p1 and p2 at strength 4 (8.7.2.4) where `far`, else p0 alone; q's with the places
/// changed over.
#[inline]
#[target_feature(enable = "sse4.1")]
fn strong([p3, p2, p1, p0, q0, q1]: [__m128i; 6], far: __m128i) -> [__m128i; 3] {
    let zero = _mm_setzero_si128();
    let low = strong_sums([p3, p2, p1, p0, q0, q1].map(|v| _mm_unpacklo_epi8(v, zero)));
    let high = strong_sums([p3, p2, p1, p0, q0, q1].map(|v| _mm_unpackhi_epi8(v, zero)));
    let ([a0, a1, a2], [b0, b1, b2]) = (low, high);
    [
        _mm_blendv_epi8(weak(p1, p0, q1), _mm_packus_epi16(a0, b0), far),
        _mm_blendv_epi8(p1, _mm_packus_epi16(a1, b1), far),
        _mm_blendv_epi8(p2, _mm_packus_epi16(a2, b2), far),
    ]
}

/// `(p2 + 2 (p1 + p0 + q0) + q1 + 4) >> 3`, `(p2 + p1 + p0 + q0 + 2) >> 2` and `(2 p3 + 3 p2 + p1 +
/// p0 + q0 + 4) >> 3` in 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn strong_sums([p3, p2, p1, p0, q0, q1]: [__m128i; 6]) -> [__m128i; 3] {
    let add = |a, b| _mm_add_epi16(a, b);
    let twice = |v| _mm_slli_epi16::<1>(v);
    let (two, four) = (_mm_set1_epi16(2), _mm_set1_epi16(4));
    let middle = add(add(p1, p0), q0);
    let all = add(middle, p2);
    [
        _mm_srli_epi16::<3>(add(add(add(p2, q1), twice(middle)), four)),
        _mm_srli_epi16::<2>(add(all, two)),
        _mm_srli_epi16::<3>(add(add(twice(add(p3, p2)), all), four)),
    ]
}

/// `(2 p1 + p0 + q1 + 2) >> 2`: the lost half of the first mean can't carry.
#[inline]
#[target_feature(enable = "sse4.1")]
fn weak(p1: __m128i, p0: __m128i, q1: __m128i) -> __m128i {
    _mm_avg_epu8(p1, mean_down(p0, q1))
}

/// A chroma edge filtered: p1 to q1; `None` where nothing changes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn chroma(v: [__m128i; 4], e: &Edge) -> Option<[__m128i; 4]> {
    let [p1, p0, q0, q1] = v;
    let tc0 = tc0(e);
    let on = filtered(v, e, tc0)?;
    if e.strong {
        let [n0, m0] = [weak(p1, p0, q1), weak(q1, q0, p1)];
        let [n0, m0] = [(p0, n0), (q0, m0)].map(|(old, new)| _mm_blendv_epi8(old, new, on));
        return Some([p1, n0, m0, q1]);
    }
    let tc = _mm_and_si128(_mm_sub_epi8(tc0, _mm_set1_epi8(-1)), on);
    let [n0, m0] = step(v, tc);
    Some([p1, n0, m0, q1])
}
