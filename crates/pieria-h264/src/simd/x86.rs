//! x86-64: SSE2, which every x86-64 processor has; checked for at run time all the same.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_cvtsi128_si32, _mm_loadl_epi64, _mm_loadu_si128, _mm_packs_epi32,
    _mm_packus_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_srai_epi32, _mm_storel_epi64,
    _mm_storeu_si128, _mm_sub_epi32, _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpackhi_epi32,
    _mm_unpackhi_epi64, _mm_unpacklo_epi8, _mm_unpacklo_epi16, _mm_unpacklo_epi32,
    _mm_unpacklo_epi64,
};

mod deblock;

pub(super) use deblock::{chroma_edge, luma_edge};

/// Whether the processor has SSE2.
pub(super) fn has_sse2() -> bool {
    std::arch::is_x86_feature_detected!("sse2")
}

/// [`super::rows_to_lanes`] on x86-64.
pub(super) fn rows_to_lanes(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    // SAFETY: `rows_to_lanes_sse2` needs SSE2, which `has_sse2` said the processor has before
    // the caller came here.
    unsafe { rows_to_lanes_sse2(rows) }
}

/// [`super::rows_to_lanes`] with SSE2: pairs of rows interleaved by bytes, those by pairs of
/// bytes, then by fours, then the two halves of the rows (0 to 7, 8 to 15) joined by eights.
#[inline]
#[target_feature(enable = "sse2")]
fn rows_to_lanes_sse2(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    let mut r = [_mm_setzero_si128(); 16];
    for (reg, row) in r.iter_mut().zip(rows) {
        // SAFETY: the load reads the 8 bytes of an array of 8.
        *reg = unsafe { _mm_loadl_epi64(row.as_ptr().cast::<__m128i>()) };
    }
    // a[j]: rows 2j and 2j + 1, byte by byte.
    let a: [__m128i; 8] = std::array::from_fn(|j| {
        let (x, y) = (r.get(2 * j), r.get(2 * j + 1));
        match (x, y) {
            (Some(&x), Some(&y)) => _mm_unpacklo_epi8(x, y),
            _ => _mm_setzero_si128(),
        }
    });
    let [a0, a1, a2, a3, a4, a5, a6, a7] = a;
    // b: four rows, by pairs: samples 0 to 3 (lo) and 4 to 7 (hi).
    let (b0l, b0h) = (_mm_unpacklo_epi16(a0, a1), _mm_unpackhi_epi16(a0, a1));
    let (b1l, b1h) = (_mm_unpacklo_epi16(a2, a3), _mm_unpackhi_epi16(a2, a3));
    let (b2l, b2h) = (_mm_unpacklo_epi16(a4, a5), _mm_unpackhi_epi16(a4, a5));
    let (b3l, b3h) = (_mm_unpacklo_epi16(a6, a7), _mm_unpackhi_epi16(a6, a7));
    // c: eight rows, by fours: two samples each.
    let c = [
        (_mm_unpacklo_epi32(b0l, b1l), _mm_unpacklo_epi32(b2l, b3l)),
        (_mm_unpackhi_epi32(b0l, b1l), _mm_unpackhi_epi32(b2l, b3l)),
        (_mm_unpacklo_epi32(b0h, b1h), _mm_unpacklo_epi32(b2h, b3h)),
        (_mm_unpackhi_epi32(b0h, b1h), _mm_unpackhi_epi32(b2h, b3h)),
    ];
    let mut lanes = [[0u8; 16]; 8];
    for (pair, (top, bottom)) in lanes.as_chunks_mut::<2>().0.iter_mut().zip(c) {
        let [first, second] = pair;
        // SAFETY: each store writes the 16 bytes of an array of 16.
        unsafe {
            _mm_storeu_si128(
                first.as_mut_ptr().cast::<__m128i>(),
                _mm_unpacklo_epi64(top, bottom),
            );
            _mm_storeu_si128(
                second.as_mut_ptr().cast::<__m128i>(),
                _mm_unpackhi_epi64(top, bottom),
            );
        }
    }
    lanes
}

/// [`super::lanes_to_rows`] on x86-64.
pub(super) fn lanes_to_rows(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { lanes_to_rows_sse2(lanes) }
}

/// [`super::lanes_to_rows`] with SSE2: pairs of lanes interleaved by bytes (lines 0 to 7 and 8
/// to 15 apart), those by pairs, then by fours, giving two rows a register.
#[inline]
#[target_feature(enable = "sse2")]
fn lanes_to_rows_sse2(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    let mut l = [_mm_setzero_si128(); 8];
    for (reg, lane) in l.iter_mut().zip(lanes) {
        // SAFETY: the load reads the 16 bytes of an array of 16.
        *reg = unsafe { _mm_loadu_si128(lane.as_ptr().cast::<__m128i>()) };
    }
    let [l0, l1, l2, l3, l4, l5, l6, l7] = l;
    let mut rows = [[0u8; 8]; 16];
    for (half, lo) in [true, false].into_iter().enumerate() {
        let pick = |x, y| {
            if lo {
                _mm_unpacklo_epi8(x, y)
            } else {
                _mm_unpackhi_epi8(x, y)
            }
        };
        // e: lanes 2j and 2j + 1 for eight lines, byte by byte.
        let (e0, e1, e2, e3) = (pick(l0, l1), pick(l2, l3), pick(l4, l5), pick(l6, l7));
        let (f0l, f0h) = (_mm_unpacklo_epi16(e0, e1), _mm_unpackhi_epi16(e0, e1));
        let (f1l, f1h) = (_mm_unpacklo_epi16(e2, e3), _mm_unpackhi_epi16(e2, e3));
        // g: two lines of eight samples each.
        let g = [
            _mm_unpacklo_epi32(f0l, f1l),
            _mm_unpackhi_epi32(f0l, f1l),
            _mm_unpacklo_epi32(f0h, f1h),
            _mm_unpackhi_epi32(f0h, f1h),
        ];
        let out = rows.get_mut(8 * half..8 * half + 8).unwrap_or_default();
        for (pair, reg) in out.as_chunks_mut::<2>().0.iter_mut().zip(g) {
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
    }
    rows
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

/// [`super::idct4_add`] with SSE2, as NEON does it: saturating packs narrow the sums, which
/// fit 16 bits, to 8 bits clipped.
#[inline]
#[target_feature(enable = "sse2")]
fn idct4_add_sse2(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    let mut rows = [_mm_setzero_si128(); 4];
    for (reg, row) in rows.iter_mut().zip(d.as_chunks::<4>().0) {
        // SAFETY: the load reads the 16 bytes of an array of 4 numbers of 4 bytes.
        *reg = unsafe { _mm_loadu_si128(row.as_ptr().cast::<__m128i>()) };
    }
    let f = transpose4(idct4_pass(transpose4(rows)));
    let r = idct4_pass(f);
    let mut out = [[0u8; 4]; 4];
    for ((o, p), v) in out.iter_mut().zip(px).zip(r) {
        let p = [p[0], p[1], p[2], p[3]].map(i32::from);
        // SAFETY: the load reads the 16 bytes of an array of 4 numbers of 4 bytes.
        let p = unsafe { _mm_loadu_si128(p.as_ptr().cast::<__m128i>()) };
        let sum = _mm_add_epi32(_mm_srai_epi32::<6>(_mm_add_epi32(v, _mm_set1_epi32(32))), p);
        let words = _mm_packs_epi32(sum, sum);
        let bytes = _mm_cvtsi128_si32(_mm_packus_epi16(words, words));
        *o = bytes.to_le_bytes();
    }
    out
}
