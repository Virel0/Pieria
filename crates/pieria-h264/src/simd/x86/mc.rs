//! Inter prediction's interpolation with SSE2 ([`crate::simd`] says how each is exact).

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_avg_epu8, _mm_cvtsi128_si32, _mm_loadu_si128,
    _mm_madd_epi16, _mm_mullo_epi16, _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi16,
    _mm_set1_epi32, _mm_setzero_si128, _mm_slli_epi16, _mm_srai_epi16, _mm_srai_epi32,
    _mm_srli_epi16, _mm_srli_si128, _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi16,
    _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

use crate::mc::interp::{ROWS, Src};

/// [`crate::simd::luma_horizontal`] on x86-64.
pub(in crate::simd) fn luma_horizontal(
    src: Src<'_>,
    r0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    // SAFETY: the function needs SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe { luma_horizontal_sse2(src, r0, wh, out) }
}

/// [`crate::simd::luma_vertical`] on x86-64.
pub(in crate::simd) fn luma_vertical(
    src: Src<'_>,
    c0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { luma_vertical_sse2(src, c0, wh, out) }
}

/// [`crate::simd::luma_centre`] on x86-64.
pub(in crate::simd) fn luma_centre(src: Src<'_>, wh: (usize, usize), out: &mut [u8; 256]) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { luma_centre_sse2(src, wh, out) }
}

/// [`crate::simd::average`] on x86-64.
pub(in crate::simd) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { average_sse2(out, other, wh) }
}

/// [`crate::simd::chroma_bilinear`] on x86-64.
pub(in crate::simd) fn chroma_bilinear(
    src: Src<'_>,
    weights: [u16; 4],
    wh: (usize, usize),
    out: &mut [u8; 64],
) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { chroma_bilinear_sse2(src, weights, wh, out) }
}

/// The 16 bytes of `bytes` from `at`, zeros past its end: a filter's last row in a reference
/// plane may need fewer than 16 at the plane's end.
#[inline]
#[target_feature(enable = "sse2")]
fn load16(bytes: &[u8], at: usize) -> __m128i {
    let tail = bytes.get(at..).unwrap_or_default();
    let mut part = [0u8; 16];
    let b = match tail.first_chunk::<16>() {
        Some(b) => b,
        None => {
            let n = tail.len().min(16);
            if let (Some(d), Some(s)) = (part.get_mut(..n), tail.get(..n)) {
                d.copy_from_slice(s);
            }
            &part
        }
    };
    // SAFETY: the load reads the 16 bytes of an array of 16.
    unsafe { _mm_loadu_si128(b.as_ptr().cast::<__m128i>()) }
}

/// Stores the first `w` bytes of `v` (16, 8, 4 or 2) at the start of `row`.
#[inline]
#[target_feature(enable = "sse2")]
fn store(row: &mut [u8], v: __m128i, w: usize) {
    if w >= 16 {
        if let Some(d) = row.first_chunk_mut::<16>() {
            // SAFETY: the store writes the 16 bytes of an array of 16.
            unsafe { _mm_storeu_si128(d.as_mut_ptr().cast::<__m128i>(), v) };
        }
    } else if w == 8 {
        if let Some(d) = row.first_chunk_mut::<8>() {
            // SAFETY: the store writes the 8 bytes of an array of 8.
            unsafe { _mm_storel_epi64(d.as_mut_ptr().cast::<__m128i>(), v) };
        }
    } else {
        let bytes = _mm_cvtsi128_si32(v).to_le_bytes();
        let n = w.min(4);
        if let (Some(d), Some(s)) = (row.get_mut(..n), bytes.get(..n)) {
            d.copy_from_slice(s);
        }
    }
}

/// The 6-tap sums (8-241) `a - 5b + 20c + 20d - 5e + f` of six vectors of 16-bit samples, lane
/// by lane: `5 (4 (c + d) - (b + e)) + a + f`. Samples are bytes, so every sum fits 16 bits.
#[inline]
#[target_feature(enable = "sse2")]
fn sum6(v: [__m128i; 6]) -> __m128i {
    let [a, b, c, d, e, f] = v;
    let t = _mm_sub_epi16(
        _mm_slli_epi16::<2>(_mm_add_epi16(c, d)),
        _mm_add_epi16(b, e),
    );
    let five_t = _mm_add_epi16(_mm_slli_epi16::<2>(t), t);
    _mm_add_epi16(five_t, _mm_add_epi16(a, f))
}

/// The 6-tap sums along a row of the 8 samples from the low 13 bytes of `v`, unrounded.
#[inline]
#[target_feature(enable = "sse2")]
fn row_sums(v: __m128i) -> __m128i {
    let z = _mm_setzero_si128();
    sum6([
        _mm_unpacklo_epi8(v, z),
        _mm_unpacklo_epi8(_mm_srli_si128::<1>(v), z),
        _mm_unpacklo_epi8(_mm_srli_si128::<2>(v), z),
        _mm_unpacklo_epi8(_mm_srli_si128::<3>(v), z),
        _mm_unpacklo_epi8(_mm_srli_si128::<4>(v), z),
        _mm_unpacklo_epi8(_mm_srli_si128::<5>(v), z),
    ])
}

/// A half sample (8-243) of each 16-bit sum, before narrowing: `(sum + 16) >> 5`, which the
/// saturating narrowing then clips to 0 to 255.
#[inline]
#[target_feature(enable = "sse2")]
fn round5(sum: __m128i) -> __m128i {
    _mm_srai_epi16::<5>(_mm_add_epi16(sum, _mm_set1_epi16(16)))
}

/// [`luma_horizontal`] with SSE2: 8 samples of a row from 16 bytes, twice for 16.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_horizontal_sse2(src: Src<'_>, r0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let at = src.at(r0 + y, 0);
        let low = round5(row_sums(load16(src.data, at)));
        let high = if w >= 16 {
            round5(row_sums(load16(src.data, at + 8)))
        } else {
            low
        };
        store(o, _mm_packus_epi16(low, high), w);
    }
}

/// [`luma_vertical`] with SSE2: 16 samples of six rows widened, each half summed down.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_vertical_sse2(src: Src<'_>, c0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    let z = _mm_setzero_si128();
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let rows: [__m128i; 6] = std::array::from_fn(|k| load16(src.data, src.at(y + k, c0)));
        let low = round5(sum6(rows.map(|r| _mm_unpacklo_epi8(r, z))));
        let high = if w >= 16 {
            round5(sum6(rows.map(|r| _mm_unpackhi_epi8(r, z))))
        } else {
            low
        };
        store(o, _mm_packus_epi16(low, high), w);
    }
}

/// The second pass of the centre samples (8-245) for 4 lanes of six rows' 16-bit sums,
/// interleaved by pairs (`a` with `f`, `b` with `e`, `c` with `d`): each pair multiplied and
/// added in 32 bits, then `(sum + 512) >> 10`.
#[inline]
#[target_feature(enable = "sse2")]
fn centre_lanes(af: __m128i, be: __m128i, cd: __m128i) -> __m128i {
    let sum = _mm_add_epi32(
        _mm_add_epi32(
            _mm_madd_epi16(af, _mm_set1_epi16(1)),
            _mm_madd_epi16(be, _mm_set1_epi16(-5)),
        ),
        _mm_madd_epi16(cd, _mm_set1_epi16(20)),
    );
    _mm_srai_epi32::<10>(_mm_add_epi32(sum, _mm_set1_epi32(512)))
}

/// The centre samples of 8 lanes from six rows of 16-bit sums, as 16-bit results.
#[inline]
#[target_feature(enable = "sse2")]
fn centre8(s: [__m128i; 6]) -> __m128i {
    let [a, b, c, d, e, f] = s;
    let low = centre_lanes(
        _mm_unpacklo_epi16(a, f),
        _mm_unpacklo_epi16(b, e),
        _mm_unpacklo_epi16(c, d),
    );
    let high = centre_lanes(
        _mm_unpackhi_epi16(a, f),
        _mm_unpackhi_epi16(b, e),
        _mm_unpackhi_epi16(c, d),
    );
    // The results are from -2,000 to 2,000 or so: the narrowing saturates nothing.
    _mm_packs_epi32(low, high)
}

/// [`luma_centre`] with SSE2: the row sums of every row of `src`, then the sums down them.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_centre_sse2(src: Src<'_>, (w, h): (usize, usize), out: &mut [u8; 256]) {
    let mut low = [_mm_setzero_si128(); ROWS];
    let mut high = [_mm_setzero_si128(); ROWS];
    for (r, (l, hi)) in low.iter_mut().zip(high.iter_mut()).take(h + 5).enumerate() {
        *l = row_sums(load16(src.data, src.at(r, 0)));
        if w >= 16 {
            *hi = row_sums(load16(src.data, src.at(r, 8)));
        }
    }
    let six = |sums: &[__m128i; ROWS], y: usize| -> [__m128i; 6] {
        std::array::from_fn(|k| sums.get(y + k).copied().unwrap_or(_mm_setzero_si128()))
    };
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let l = centre8(six(&low, y));
        let hi = if w >= 16 { centre8(six(&high, y)) } else { l };
        store(o, _mm_packus_epi16(l, hi), w);
    }
}

/// [`average`] with SSE2: rounding means of bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn average_sse2(out: &mut [u8; 256], other: &[u8; 256], (w, h): (usize, usize)) {
    for (o, p) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<16>().0)
        .take(h)
    {
        let v = _mm_avg_epu8(load16(o, 0), load16(p, 0));
        store(o, v, w);
    }
}

/// [`chroma_bilinear`] with SSE2: each corner's 8 samples widened, weighted and summed in 16
/// bits, then `(sum + 32) >> 6`.
#[inline]
#[target_feature(enable = "sse2")]
fn chroma_bilinear_sse2(
    src: Src<'_>,
    weights: [u16; 4],
    (w, h): (usize, usize),
    out: &mut [u8; 64],
) {
    let z = _mm_setzero_si128();
    let [wa, wb, wc, wd] = weights.map(|x| _mm_set1_epi16(x as i16));
    let widen = |v: __m128i| {
        (
            _mm_unpacklo_epi8(v, z),
            _mm_unpacklo_epi8(_mm_srli_si128::<1>(v), z),
        )
    };
    for (r, o) in out.as_chunks_mut::<8>().0.iter_mut().take(h).enumerate() {
        let (a, b) = widen(load16(src.data, src.at(r, 0)));
        let (c, d) = widen(load16(src.data, src.at(r + 1, 0)));
        let sum = _mm_add_epi16(
            _mm_add_epi16(_mm_mullo_epi16(a, wa), _mm_mullo_epi16(b, wb)),
            _mm_add_epi16(_mm_mullo_epi16(c, wc), _mm_mullo_epi16(d, wd)),
        );
        let v = _mm_srli_epi16::<6>(_mm_add_epi16(sum, _mm_set1_epi16(32)));
        store(o, _mm_packus_epi16(v, v), w);
    }
}
