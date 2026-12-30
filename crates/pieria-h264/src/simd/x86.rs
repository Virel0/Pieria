//! x86-64: SSE2, which every x86-64 processor has, checked for at run time all the same, and
//! SSSE3 for inter prediction's filters.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_adds_epi16, _mm_cvtsi64_si128, _mm_loadl_epi64, _mm_loadu_si128,
    _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_srai_epi32,
    _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi32, _mm_unpackhi_epi8, _mm_unpackhi_epi16,
    _mm_unpackhi_epi32, _mm_unpackhi_epi64, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
    _mm_unpacklo_epi32, _mm_unpacklo_epi64,
};

mod across;
mod along;
mod chroma;
mod deblock;
mod mc;
mod rows;
mod weighted;

pub(super) use across::{chroma_across, luma_across};
pub(super) use along::{chroma_along, luma_along};
pub(super) use chroma::{chroma_pair, chroma_put};
pub(super) use deblock::{chroma_edge, luma_edge};
pub(super) use mc::{
    average, chroma_bilinear, luma_centre, luma_horizontal, luma_put, luma_quarter, luma_vertical,
    mean_word,
};
pub(super) use weighted::put_mixed;

/// Whether the processor has SSE2.
pub(super) fn has_sse2() -> bool {
    std::arch::is_x86_feature_detected!("sse2")
}

/// Whether the processor has SSSE3.
pub(super) fn has_ssse3() -> bool {
    std::arch::is_x86_feature_detected!("ssse3")
}

/// [`super::rows_to_lanes`] on x86-64.
#[inline(always)]
pub(super) fn rows_to_lanes(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    // SAFETY: `rows_to_lanes_sse2` needs SSE2, which `has_sse2` said the processor has before
    // the caller came here.
    unsafe { rows_to_lanes_sse2(rows) }
}

/// [`super::rows_to_lanes`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn rows_to_lanes_sse2(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    let mut r = [_mm_setzero_si128(); 16];
    for (reg, row) in r.iter_mut().zip(rows) {
        // SAFETY: the load reads the 8 bytes of an array of 8.
        *reg = unsafe { _mm_loadl_epi64(row.as_ptr().cast::<__m128i>()) };
    }
    let mut lanes = [[0u8; 16]; 8];
    for (lane, reg) in lanes.iter_mut().zip(lanes_of(r)) {
        // SAFETY: the store writes the 16 bytes of an array of 16.
        unsafe { _mm_storeu_si128(lane.as_mut_ptr().cast::<__m128i>(), reg) };
    }
    lanes
}

/// 16 rows of 8 samples, each in a register's low half, as 8 lanes of 16: pairs of rows
/// interleaved by bytes, those by pairs of bytes, then by fours, then the two halves of the
/// rows (0 to 7, 8 to 15) joined by eights.
#[inline]
#[target_feature(enable = "sse2")]
fn lanes_of(r: [__m128i; 16]) -> [__m128i; 8] {
    let [
        r0,
        r1,
        r2,
        r3,
        r4,
        r5,
        r6,
        r7,
        r8,
        r9,
        r10,
        r11,
        r12,
        r13,
        r14,
        r15,
    ] = r;
    // a: two rows, byte by byte.
    let (a0, a1) = (_mm_unpacklo_epi8(r0, r1), _mm_unpacklo_epi8(r2, r3));
    let (a2, a3) = (_mm_unpacklo_epi8(r4, r5), _mm_unpacklo_epi8(r6, r7));
    let (a4, a5) = (_mm_unpacklo_epi8(r8, r9), _mm_unpacklo_epi8(r10, r11));
    let (a6, a7) = (_mm_unpacklo_epi8(r12, r13), _mm_unpacklo_epi8(r14, r15));
    // b: four rows, by pairs: samples 0 to 3 (lo) and 4 to 7 (hi).
    let (b0l, b0h) = (_mm_unpacklo_epi16(a0, a1), _mm_unpackhi_epi16(a0, a1));
    let (b1l, b1h) = (_mm_unpacklo_epi16(a2, a3), _mm_unpackhi_epi16(a2, a3));
    let (b2l, b2h) = (_mm_unpacklo_epi16(a4, a5), _mm_unpackhi_epi16(a4, a5));
    let (b3l, b3h) = (_mm_unpacklo_epi16(a6, a7), _mm_unpackhi_epi16(a6, a7));
    // c: eight rows, by fours: two samples each.
    let (c0t, c0b) = (_mm_unpacklo_epi32(b0l, b1l), _mm_unpacklo_epi32(b2l, b3l));
    let (c1t, c1b) = (_mm_unpackhi_epi32(b0l, b1l), _mm_unpackhi_epi32(b2l, b3l));
    let (c2t, c2b) = (_mm_unpacklo_epi32(b0h, b1h), _mm_unpacklo_epi32(b2h, b3h));
    let (c3t, c3b) = (_mm_unpackhi_epi32(b0h, b1h), _mm_unpackhi_epi32(b2h, b3h));
    [
        _mm_unpacklo_epi64(c0t, c0b),
        _mm_unpackhi_epi64(c0t, c0b),
        _mm_unpacklo_epi64(c1t, c1b),
        _mm_unpackhi_epi64(c1t, c1b),
        _mm_unpacklo_epi64(c2t, c2b),
        _mm_unpackhi_epi64(c2t, c2b),
        _mm_unpacklo_epi64(c3t, c3b),
        _mm_unpackhi_epi64(c3t, c3b),
    ]
}

/// [`super::lanes_to_rows`] on x86-64.
#[inline(always)]
pub(super) fn lanes_to_rows(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { lanes_to_rows_sse2(lanes) }
}

/// [`super::lanes_to_rows`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn lanes_to_rows_sse2(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    let mut l = [_mm_setzero_si128(); 8];
    for (reg, lane) in l.iter_mut().zip(lanes) {
        // SAFETY: the load reads the 16 bytes of an array of 16.
        *reg = unsafe { _mm_loadu_si128(lane.as_ptr().cast::<__m128i>()) };
    }
    let mut rows = [[0u8; 8]; 16];
    for (pair, reg) in rows.as_chunks_mut::<2>().0.iter_mut().zip(rows_of(l)) {
        let [first, second] = pair;
        // SAFETY: each store writes the 8 bytes of an array of 8.
        unsafe {
            _mm_storel_epi64(first.as_mut_ptr().cast::<__m128i>(), reg);
            _mm_storel_epi64(
                second.as_mut_ptr().cast::<__m128i>(),
                _mm_unpackhi_epi64(reg, reg),
            );
        }
    }
    rows
}

/// 8 lanes of 16 samples as 16 rows of 8, rows `2j` and `2j + 1` in the halves of register
/// `j`: pairs of lanes interleaved by bytes (lines 0 to 7 and 8 to 15 apart), those by pairs,
/// then by fours.
#[inline]
#[target_feature(enable = "sse2")]
fn rows_of([l0, l1, l2, l3, l4, l5, l6, l7]: [__m128i; 8]) -> [__m128i; 8] {
    // e: two lanes for eight lines, byte by byte.
    let (e0, e1) = (_mm_unpacklo_epi8(l0, l1), _mm_unpacklo_epi8(l2, l3));
    let (e2, e3) = (_mm_unpacklo_epi8(l4, l5), _mm_unpacklo_epi8(l6, l7));
    let (e4, e5) = (_mm_unpackhi_epi8(l0, l1), _mm_unpackhi_epi8(l2, l3));
    let (e6, e7) = (_mm_unpackhi_epi8(l4, l5), _mm_unpackhi_epi8(l6, l7));
    // f: four lanes for four lines.
    let (f0l, f0h) = (_mm_unpacklo_epi16(e0, e1), _mm_unpackhi_epi16(e0, e1));
    let (f1l, f1h) = (_mm_unpacklo_epi16(e2, e3), _mm_unpackhi_epi16(e2, e3));
    let (f2l, f2h) = (_mm_unpacklo_epi16(e4, e5), _mm_unpackhi_epi16(e4, e5));
    let (f3l, f3h) = (_mm_unpacklo_epi16(e6, e7), _mm_unpackhi_epi16(e6, e7));
    // Two lines of eight samples each.
    [
        _mm_unpacklo_epi32(f0l, f1l),
        _mm_unpackhi_epi32(f0l, f1l),
        _mm_unpacklo_epi32(f0h, f1h),
        _mm_unpackhi_epi32(f0h, f1h),
        _mm_unpacklo_epi32(f2l, f3l),
        _mm_unpackhi_epi32(f2l, f3l),
        _mm_unpacklo_epi32(f2h, f3h),
        _mm_unpackhi_epi32(f2h, f3h),
    ]
}

/// [`super::idct4_add`] on x86-64.
pub(super) fn idct4_add(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { idct4_add_sse2(d, px) }
}

/// One pass of the 4x4 inverse transform (8-338 to 8-345) on four vectors, lane by lane.
#[inline]
#[target_feature(enable = "sse2")]
fn idct4_pass(v: [__m128i; 4]) -> [__m128i; 4] {
    let [d0, d1, d2, d3] = v;
    let e0 = _mm_add_epi32(d0, d2);
    let e1 = _mm_sub_epi32(d0, d2);
    let e2 = _mm_sub_epi32(_mm_srai_epi32::<1>(d1), d3);
    let e3 = _mm_add_epi32(d1, _mm_srai_epi32::<1>(d3));
    [
        _mm_add_epi32(e0, e3),
        _mm_add_epi32(e1, e2),
        _mm_sub_epi32(e1, e2),
        _mm_sub_epi32(e0, e3),
    ]
}

/// Transposes a 4x4 block of 32-bit numbers held a row a vector.
#[inline]
#[target_feature(enable = "sse2")]
fn transpose4(v: [__m128i; 4]) -> [__m128i; 4] {
    let [a, b, c, d] = v;
    let (ab0, ab1) = (_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b));
    let (cd0, cd1) = (_mm_unpacklo_epi32(c, d), _mm_unpackhi_epi32(c, d));
    [
        _mm_unpacklo_epi64(ab0, cd0),
        _mm_unpackhi_epi64(ab0, cd0),
        _mm_unpacklo_epi64(ab1, cd1),
        _mm_unpackhi_epi64(ab1, cd1),
    ]
}

/// Two rows of a 4x4 block's samples, each a 32-bit number in a register, as eight 16-bit
/// lanes.
#[inline]
#[target_feature(enable = "sse2")]
fn widen_rows(a: &[u8; 4], b: &[u8; 4]) -> __m128i {
    let pair = u64::from(u32::from_le_bytes(*a)) | u64::from(u32::from_le_bytes(*b)) << 32;
    _mm_unpacklo_epi8(_mm_cvtsi64_si128(pair as i64), _mm_setzero_si128())
}

/// The 4x4 inverse transform (8.5.12.2), its rows rounded and shifted, `(sum + 32) >> 6`: the
/// rows' pass on the transposed block (each lane a row), then the columns' pass on it transposed
/// back.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn idct4(d: &[i32; 16]) -> [__m128i; 4] {
    let mut rows = [_mm_setzero_si128(); 4];
    for (reg, row) in rows.iter_mut().zip(d.as_chunks::<4>().0) {
        // SAFETY: the load reads the 16 bytes of an array of 4 numbers of 4 bytes.
        *reg = unsafe { _mm_loadu_si128(row.as_ptr().cast::<__m128i>()) };
    }
    let f = transpose4(idct4_pass(transpose4(rows)));
    let round = _mm_set1_epi32(32);
    idct4_pass(f).map(|v| _mm_srai_epi32::<6>(_mm_add_epi32(v, round)))
}

/// [`super::idct4_add`] with SSE2. The residual is narrowed to
/// 16 bits with saturation and added to the samples with saturation, two rows to a vector, and
/// the sums narrowed to bytes with saturation. That clips as the twin does: a residual past 16
/// bits stays past the samples' range whatever sample is added to it. The samples go from
/// their rows to the vectors through registers, and the block comes back in one store.
#[inline]
#[target_feature(enable = "sse2")]
fn idct4_add_sse2(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    let [r0, r1, r2, r3] = idct4(d);
    let [p0, p1, p2, p3] = px;
    let upper = _mm_adds_epi16(_mm_packs_epi32(r0, r1), widen_rows(p0, p1));
    let lower = _mm_adds_epi16(_mm_packs_epi32(r2, r3), widen_rows(p2, p3));
    let mut out = [0u8; 16];
    // SAFETY: the store writes the 16 bytes of an array of 16.
    unsafe {
        _mm_storeu_si128(
            out.as_mut_ptr().cast::<__m128i>(),
            _mm_packus_epi16(upper, lower),
        )
    };
    let (rows, _) = out.as_chunks::<4>();
    std::array::from_fn(|y| rows.get(y).copied().unwrap_or_default())
}

/// [`super::idct8_add`] on x86-64.
pub(super) fn idct8_add(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { idct8_add_sse2(d, px) }
}

/// One pass of the 8x8 inverse transform (8-326 to 8-357, as `transform::idct8`) on eight
/// vectors, lane by lane.
#[inline]
#[target_feature(enable = "sse2")]
fn idct8_pass(v: [__m128i; 8]) -> [__m128i; 8] {
    let [d0, d1, d2, d3, d4, d5, d6, d7] = v;
    let (add, sub) = (_mm_add_epi32, _mm_sub_epi32);
    let half = |x| _mm_srai_epi32::<1>(x);
    let quarter = |x| _mm_srai_epi32::<2>(x);
    let a0 = add(d0, d4);
    let a4 = sub(d0, d4);
    let a2 = sub(half(d2), d6);
    let a6 = add(d2, half(d6));
    let (b0, b2, b4, b6) = (add(a0, a6), add(a4, a2), sub(a4, a2), sub(a0, a6));
    let a1 = sub(sub(sub(d5, d3), d7), half(d7));
    let a3 = sub(sub(add(d1, d7), d3), half(d3));
    let a5 = add(add(sub(d7, d1), d5), half(d5));
    let a7 = add(add(add(d3, d5), d1), half(d1));
    let b1 = add(a1, quarter(a7));
    let b7 = sub(a7, quarter(a1));
    let b3 = add(a3, quarter(a5));
    let b5 = sub(quarter(a3), a5);
    [
        add(b0, b7),
        add(b2, b5),
        add(b4, b3),
        add(b6, b1),
        sub(b6, b1),
        sub(b4, b3),
        sub(b2, b5),
        sub(b0, b7),
    ]
}

/// The 8x8 inverse transform (8.5.13.2), rounded and shifted, as NEON does it: columns 0 to 3
/// of each row, then columns 4 to 7. The block's 4x4 quarters are transposed so that the rows'
/// pass has a row in each lane, then back so that the columns' pass has a column in each lane.
/// Compiled for each depth `BITS`, though none uses it, so that each has one caller to be inlined
/// into: `inline(always)` can't go with `target_feature`.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn idct8<const BITS: u32>(d: &[i32; 64]) -> ([__m128i; 8], [__m128i; 8]) {
    let mut left = [_mm_setzero_si128(); 8];
    let mut right = [_mm_setzero_si128(); 8];
    for ((l, r), row) in left
        .iter_mut()
        .zip(right.iter_mut())
        .zip(d.as_chunks::<8>().0)
    {
        let (a, b) = row.split_at(4);
        // SAFETY: each load reads 4 numbers of a half of an array of 8, 4 long.
        unsafe {
            *l = _mm_loadu_si128(a.as_ptr().cast::<__m128i>());
            *r = _mm_loadu_si128(b.as_ptr().cast::<__m128i>());
        }
    }
    let [l0, l1, l2, l3, l4, l5, l6, l7] = left;
    let [r0, r1, r2, r3, r4, r5, r6, r7] = right;
    // Element k of rows 0 to 3, then of rows 4 to 7.
    let [a0, a1, a2, a3] = transpose4([l0, l1, l2, l3]);
    let [b0, b1, b2, b3] = transpose4([r0, r1, r2, r3]);
    let [c0, c1, c2, c3] = transpose4([l4, l5, l6, l7]);
    let [e0, e1, e2, e3] = transpose4([r4, r5, r6, r7]);
    let [t0, t1, t2, t3, t4, t5, t6, t7] = idct8_pass([a0, a1, a2, a3, b0, b1, b2, b3]);
    let [u0, u1, u2, u3, u4, u5, u6, u7] = idct8_pass([c0, c1, c2, c3, e0, e1, e2, e3]);
    // Row y's columns 0 to 3, then its columns 4 to 7.
    let [g0, g1, g2, g3] = transpose4([t0, t1, t2, t3]);
    let [g4, g5, g6, g7] = transpose4([u0, u1, u2, u3]);
    let [k0, k1, k2, k3] = transpose4([t4, t5, t6, t7]);
    let [k4, k5, k6, k7] = transpose4([u4, u5, u6, u7]);
    let round = |v| _mm_srai_epi32::<6>(_mm_add_epi32(v, _mm_set1_epi32(32)));
    (
        idct8_pass([g0, g1, g2, g3, g4, g5, g6, g7]).map(round),
        idct8_pass([k0, k1, k2, k3, k4, k5, k6, k7]).map(round),
    )
}

/// [`super::idct8_add`] with SSE2: the residual added and narrowed with saturating packs.
#[inline]
#[target_feature(enable = "sse2")]
fn idct8_add_sse2(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    let (lo, hi) = idct8::<8>(d);
    let mut out = [[0u8; 8]; 8];
    let zero = _mm_setzero_si128();
    for (((o, p), l), h) in out.iter_mut().zip(px).zip(lo).zip(hi) {
        // SAFETY: the load reads the 8 bytes of an array of 8.
        let bytes = unsafe { _mm_loadl_epi64(p.as_ptr().cast::<__m128i>()) };
        let words = _mm_unpacklo_epi8(bytes, zero);
        let (pa, pb) = (
            _mm_unpacklo_epi16(words, zero),
            _mm_unpackhi_epi16(words, zero),
        );
        let sa = _mm_add_epi32(l, pa);
        let sb = _mm_add_epi32(h, pb);
        let packed = _mm_packus_epi16(_mm_packs_epi32(sa, sb), zero);
        // SAFETY: the store writes the 8 bytes of an array of 8.
        unsafe { _mm_storel_epi64(o.as_mut_ptr().cast::<__m128i>(), packed) };
    }
    out
}
