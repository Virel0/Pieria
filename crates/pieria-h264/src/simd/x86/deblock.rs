//! The deblocking filter's arithmetic with SSE2 ([`crate::simd::luma_edge`] and
//! [`crate::simd::chroma_edge`]): 16 lanes of bytes. SSE2 compares bytes only as signed
//! numbers, so `|a - b| < t` is taken as `t - |a - b|`, saturating, being nonzero, and
//! `|a - b|` as the two saturating differences joined. The filter at bS below 4 stays in
//! bytes ([`step`], [`toward`]), as does [`weak_side`]; the strong filter's sums are worked in
//! 16-bit halves.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_adds_epu8, _mm_and_si128, _mm_andnot_si128,
    _mm_avg_epu8, _mm_cmpeq_epi8, _mm_cmpgt_epi8, _mm_loadu_si128, _mm_max_epu8, _mm_min_epu8,
    _mm_movemask_epi8, _mm_or_si128, _mm_packus_epi16, _mm_set1_epi8, _mm_set1_epi16,
    _mm_setzero_si128, _mm_slli_epi16, _mm_srli_epi16, _mm_storeu_si128, _mm_sub_epi8,
    _mm_subs_epu8, _mm_unpackhi_epi8, _mm_unpacklo_epi8, _mm_unpacklo_epi64, _mm_xor_si128,
};

use crate::simd::Edge;

/// [`crate::simd::luma_edge`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn luma_edge(rows: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    // SAFETY: `luma_edge_sse2` needs SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe { luma_edge_sse2(rows, e) }
}

/// [`crate::simd::chroma_edge`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn chroma_edge(rows: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    // SAFETY: as for `luma_edge`.
    unsafe { chroma_edge_sse2(rows, e) }
}

/// A pair of 16-bit halves: lanes 0 to 7, then 8 to 15.
type Halves = [__m128i; 2];

/// A row of 16 samples as a register.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn reg(row: &[u8; 16]) -> __m128i {
    // SAFETY: the load reads the 16 bytes of an array of 16.
    unsafe { _mm_loadu_si128(row.as_ptr().cast::<__m128i>()) }
}

/// A register as a row of 16 samples.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn bytes(reg: __m128i) -> [u8; 16] {
    let mut row = [0u8; 16];
    store(&mut row, reg);
    row
}

/// The rows of an edge as registers.
#[inline]
#[target_feature(enable = "sse2")]
fn load<const K: usize>(rows: &[[u8; 16]; K]) -> [__m128i; K] {
    let mut v = [_mm_setzero_si128(); K];
    for (r, row) in v.iter_mut().zip(rows) {
        *r = reg(row);
    }
    v
}

/// Stores `reg` into `row`.
#[inline]
#[target_feature(enable = "sse2")]
fn store(row: &mut [u8; 16], reg: __m128i) {
    // SAFETY: the store writes the 16 bytes of an array of 16.
    unsafe { _mm_storeu_si128(row.as_mut_ptr().cast::<__m128i>(), reg) };
}

/// `a` where `mask` is all ones, else `b`.
#[inline]
#[target_feature(enable = "sse2")]
fn select(mask: __m128i, a: __m128i, b: __m128i) -> __m128i {
    _mm_or_si128(_mm_and_si128(mask, a), _mm_andnot_si128(mask, b))
}

/// All ones in each byte lane where `|a - b| < t`, unsigned.
#[inline]
#[target_feature(enable = "sse2")]
fn closer(a: __m128i, b: __m128i, t: __m128i) -> __m128i {
    let d = _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a));
    let none = _mm_cmpeq_epi8(_mm_subs_epu8(t, d), _mm_setzero_si128());
    _mm_xor_si128(none, _mm_cmpeq_epi8(d, d))
}

/// The bytes of `v` as 16-bit numbers, unsigned.
#[inline]
#[target_feature(enable = "sse2")]
fn widen(v: __m128i) -> Halves {
    let z = _mm_setzero_si128();
    [_mm_unpacklo_epi8(v, z), _mm_unpackhi_epi8(v, z)]
}

/// α and β of each half as vectors, and the lanes' tC0.
#[inline]
#[target_feature(enable = "sse2")]
fn thresholds(e: &Edge) -> (__m128i, __m128i, __m128i) {
    let [a0, a1] = e.alpha.map(|v| v as i8);
    let [b0, b1] = e.beta.map(|v| v as i8);
    // SAFETY: the load reads the 16 bytes of an array of 16.
    let tc0 = unsafe { _mm_loadu_si128(e.tc0.as_ptr().cast::<__m128i>()) };
    (
        _mm_unpacklo_epi64(_mm_set1_epi8(a0), _mm_set1_epi8(a1)),
        _mm_unpacklo_epi64(_mm_set1_epi8(b0), _mm_set1_epi8(b1)),
        tc0,
    )
}

/// `|a - b|` in each byte lane.
#[inline]
#[target_feature(enable = "sse2")]
fn apart(a: __m128i, b: __m128i) -> __m128i {
    _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a))
}

/// `filterSamplesFlag` (8-468) of each lane: bS not 0 (every lane where `strong`), and the
/// three differences within α and β. The two differences β bounds are taken as their larger,
/// and a lane passes where neither bound less its difference comes to nothing.
#[inline]
#[target_feature(enable = "sse2")]
fn filtered(
    [p1, p0, q0, q1]: [__m128i; 4],
    (alpha, beta, tc0): (__m128i, __m128i, __m128i),
    strong: bool,
) -> __m128i {
    let within = _mm_subs_epu8(beta, _mm_max_epu8(apart(p1, p0), apart(q1, q0)));
    let room = _mm_min_epu8(_mm_subs_epu8(alpha, apart(p0, q0)), within);
    let far = _mm_cmpeq_epi8(room, _mm_setzero_si128());
    if strong {
        _mm_xor_si128(far, _mm_cmpeq_epi8(far, far))
    } else {
        _mm_andnot_si128(far, _mm_cmpgt_epi8(tc0, _mm_set1_epi8(-1)))
    }
}

/// `v >> 1` in each byte lane, unsigned.
#[inline]
#[target_feature(enable = "sse2")]
fn halve(v: __m128i) -> __m128i {
    _mm_and_si128(_mm_srli_epi16::<1>(v), _mm_set1_epi8(0x7F))
}

/// p0 and q0 of the filter at bS below 4 (8-470 to 8-473, 8-477): `Clip1(p0 + Δ)` and
/// `Clip1(q0 - Δ)` with Δ `((q0 - p0) * 4 + (p1 - q1) + 4) >> 3` clipped to ±`tc`, in bytes.
/// `tc` is at most 96, and 0 in a lane that isn't filtered, which keeps its samples.
///
/// With `~x` for `255 - x`: `(p1 - q1) >> 2` is `g - 64`, `g` being `(p1 + ~q1 + 1) >> 2`, a
/// rounded mean halved; and `q0 - p0` is `q0 + ~p0 - 255`, a sum of `2 h + l` with `l` its low
/// bit. Δ before clipping, `(q0 - p0 + 1 + ((p1 - q1) >> 2)) >> 1`, is then
/// `h + ((l + g) >> 1) - 159`, of which `h + m` is at most 319. It is taken in two parts, how far
/// it is above 0 and how far below, each by saturating bytes and cut at `tc`: where the sum
/// saturates at 255 the part above is 96 at least, so the cut gives `tc` all the same. Adding
/// one part and taking off the other, saturating, is `Clip1`.
#[inline]
#[target_feature(enable = "sse2")]
fn step([p1, p0, q0, q1]: [__m128i; 4], tc: __m128i) -> [__m128i; 2] {
    let ones = _mm_cmpeq_epi8(p0, p0);
    let g = halve(_mm_avg_epu8(p1, _mm_xor_si128(q1, ones)));
    let not_p0 = _mm_xor_si128(p0, ones);
    let l = _mm_and_si128(_mm_xor_si128(q0, not_p0), _mm_set1_epi8(1));
    let h = _mm_sub_epi8(_mm_avg_epu8(q0, not_p0), l);
    let m = halve(_mm_add_epi8(l, g));
    let mid = _mm_set1_epi8(159u8 as i8);
    let up = _mm_min_epu8(_mm_subs_epu8(_mm_adds_epu8(h, m), mid), tc);
    let down = _mm_min_epu8(_mm_subs_epu8(_mm_subs_epu8(mid, h), m), tc);
    [
        _mm_subs_epu8(_mm_adds_epu8(p0, up), down),
        _mm_adds_epu8(_mm_subs_epu8(q0, up), down),
    ]
}

/// p1 (or q1) of the filter at bS below 4 (8-479, 8-480): `p1 + Clip3(-t, t, (p2 + avg - (p1 <<
/// 1)) >> 1)`, `avg` being `(p0 + q0 + 1) >> 1`, in bytes: `(p2 + avg) >> 1` kept within `t` of
/// p1. `t` is tC0, or 0 in a lane that keeps its p1.
#[inline]
#[target_feature(enable = "sse2")]
fn toward(p2: __m128i, p1: __m128i, avg: __m128i, t: __m128i) -> __m128i {
    let low = _mm_and_si128(_mm_xor_si128(p2, avg), _mm_set1_epi8(1));
    let x = _mm_sub_epi8(_mm_avg_epu8(p2, avg), low);
    _mm_min_epu8(_mm_max_epu8(x, _mm_subs_epu8(p1, t)), _mm_adds_epu8(p1, t))
}

/// `(x + 2^(N - 1)) >> N` of each 16-bit lane of both halves, packed to bytes: the sums here
/// are of samples and never negative.
#[inline]
#[target_feature(enable = "sse2")]
fn round<const N: i32>([x0, x1]: Halves) -> __m128i {
    let r = _mm_set1_epi16(1i16 << (N - 1));
    _mm_packus_epi16(
        _mm_srli_epi16::<N>(_mm_add_epi16(x0, r)),
        _mm_srli_epi16::<N>(_mm_add_epi16(x1, r)),
    )
}

/// `a + b` of both halves.
#[inline]
#[target_feature(enable = "sse2")]
fn add([a0, a1]: Halves, [b0, b1]: Halves) -> Halves {
    [_mm_add_epi16(a0, b0), _mm_add_epi16(a1, b1)]
}

/// `2 a` of both halves.
#[inline]
#[target_feature(enable = "sse2")]
fn twice([a0, a1]: Halves) -> Halves {
    [_mm_slli_epi16::<1>(a0), _mm_slli_epi16::<1>(a1)]
}

/// One side of the strong filter (8.7.2.4), p's as written (q's with the rows reversed): p0, p1
/// and p2 where `sp`, else p0 from p1, p0 and q1 and the rest kept.
#[inline]
#[target_feature(enable = "sse2")]
fn strong_side([p3, p2, p1, p0, q0, q1]: [__m128i; 6], sp: __m128i) -> [__m128i; 3] {
    let (w3, w2, w1) = (widen(p3), widen(p2), widen(p1));
    let sum = add(add(w1, widen(p0)), widen(q0));
    let s0 = round::<3>(add(add(w2, widen(q1)), twice(sum)));
    let s1 = round::<2>(add(sum, w2));
    let s2 = round::<3>(add(add(twice(add(w3, w2)), w2), sum));
    let weak = weak_side(p1, p0, q1);
    [select(sp, s0, weak), select(sp, s1, p1), select(sp, s2, p2)]
}

/// `(2 p1 + p0 + q1 + 2) >> 2`: p0 of the strong filter where it doesn't reach p1 and p2, and
/// chroma's p0 at bS 4 (8-488). In bytes: the rounded mean of p1 with `(p0 + q1) >> 1`, whose
/// lost half can't carry.
#[inline]
#[target_feature(enable = "sse2")]
fn weak_side(p1: __m128i, p0: __m128i, q1: __m128i) -> __m128i {
    let low = _mm_and_si128(_mm_xor_si128(p0, q1), _mm_set1_epi8(1));
    _mm_avg_epu8(p1, _mm_sub_epi8(_mm_avg_epu8(p0, q1), low))
}

/// [`crate::simd::luma_edge`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_edge_sse2(rows: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    let Some(out) = luma_filter(load(rows), e) else {
        return false;
    };
    for (row, new) in rows.iter_mut().skip(1).zip(out) {
        store(row, new);
    }
    true
}

/// A luma edge's 16 lines filtered with `e`, from registers to registers: p3 to q3 in, p2 to
/// q2 out, or `None` where no line is filtered.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn luma_filter(
    [p3, p2, p1, p0, q0, q1, q2, q3]: [__m128i; 8],
    e: &Edge,
) -> Option<[__m128i; 6]> {
    let t = thresholds(e);
    let on = filtered([p1, p0, q0, q1], t, e.strong);
    if _mm_movemask_epi8(on) == 0 {
        return None;
    }
    let (alpha, beta, tc0) = t;
    let ap = _mm_and_si128(closer(p2, p0, beta), on);
    let aq = _mm_and_si128(closer(q2, q0, beta), on);
    if !e.strong {
        // tC = tC0 + ap + aq (8-469), the comparisons' all-ones being -1; 0 where the lane
        // isn't filtered, as is the tC0 its p1 or q1 moves by where ap or aq fails.
        let tc = _mm_and_si128(_mm_sub_epi8(_mm_sub_epi8(tc0, ap), aq), on);
        let [n0, m0] = step([p1, p0, q0, q1], tc);
        let avg = _mm_avg_epu8(p0, q0);
        let n1 = toward(p2, p1, avg, _mm_and_si128(tc0, ap));
        let m1 = toward(q2, q1, avg, _mm_and_si128(tc0, aq));
        return Some([p2, n1, n0, m0, m1, q2]);
    }
    // (α >> 2) + 2, by bytes: α >> 2 is below 64, so a 16-bit shift's spill into the byte
    // below is masked off.
    let quarter = _mm_and_si128(_mm_srli_epi16::<2>(alpha), _mm_set1_epi8(0x3F));
    let close = closer(p0, q0, plus_two(quarter));
    let [n0, n1, n2] = strong_side([p3, p2, p1, p0, q0, q1], _mm_and_si128(ap, close));
    let [m0, m1, m2] = strong_side([q3, q2, q1, q0, p0, p1], _mm_and_si128(aq, close));
    Some([
        select(on, n2, p2),
        select(on, n1, p1),
        select(on, n0, p0),
        select(on, m0, q0),
        select(on, m1, q1),
        select(on, m2, q2),
    ])
}

/// `v + 2` in each byte lane, for bytes below 254.
#[inline]
#[target_feature(enable = "sse2")]
fn plus_two(v: __m128i) -> __m128i {
    _mm_sub_epi8(v, _mm_set1_epi8(-2))
}

/// [`crate::simd::chroma_edge`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn chroma_edge_sse2(rows: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    let Some([n0, m0]) = chroma_filter(load(rows), e) else {
        return false;
    };
    let [_, r0, r1, _] = rows;
    store(r0, n0);
    store(r1, m0);
    true
}

/// A chroma edge's 16 lines filtered with `e`, from registers to registers: p1 to q1 in, p0
/// and q0 out, or `None` where no line is filtered.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn chroma_filter([p1, p0, q0, q1]: [__m128i; 4], e: &Edge) -> Option<[__m128i; 2]> {
    let t = thresholds(e);
    let on = filtered([p1, p0, q0, q1], t, e.strong);
    if _mm_movemask_epi8(on) == 0 {
        return None;
    }
    if e.strong {
        let (n0, m0) = (weak_side(p1, p0, q1), weak_side(q1, q0, p1));
        return Some([select(on, n0, p0), select(on, m0, q0)]);
    }
    // tC = tC0 + 1 (8-470), 0 where the lane isn't filtered.
    let tc = _mm_and_si128(_mm_sub_epi8(t.2, _mm_set1_epi8(-1)), on);
    Some(step([p1, p0, q0, q1], tc))
}
