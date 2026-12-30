//! Inter prediction's interpolation ([`crate::simd`] says how each is exact): the luma filters
//! with SSSE3, whose byte shuffle lays a row's samples out in pairs and whose
//! `_mm_maddubs_epi16` multiplies each pair by its two taps and adds; the rest with SSE2.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_avg_epu8, _mm_cvtsi64_si128, _mm_cvtsi128_si32,
    _mm_cvtsi128_si64, _mm_loadu_si128, _mm_madd_epi16, _mm_maddubs_epi16, _mm_mullo_epi16,
    _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi8, _mm_set1_epi16, _mm_set1_epi32,
    _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_srai_epi16, _mm_srai_epi32,
    _mm_srli_epi16, _mm_srli_si128, _mm_storel_epi64, _mm_storeu_si128, _mm_unpackhi_epi8,
    _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16, _mm_unpacklo_epi64,
};

use super::deblock::{bytes, reg};
use super::rows::{Rows, copied, held, of_copy};
use crate::mc::interp::Src;
use crate::simd::window::Window;

/// What a half sample is averaged with before it is stored: nothing.
const ALONE: u8 = 0;
/// The first of the two whole samples it lies between.
const BEFORE: u8 = 1;
/// The second of them.
const AFTER: u8 = 2;
/// The sample of another prediction, a [`Half`].
const OVER: u8 = 3;

/// Where a block's samples go: a plane, or a prediction's own array, the first sample's place
/// in it and the distance between rows.
pub(super) type To<'a> = (&'a mut [u8], usize, usize);

/// [`crate::simd::luma_horizontal`] on x86-64.
pub(in crate::simd) fn luma_horizontal(
    src: Src<'_>,
    r0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    let src = Src {
        origin: src.at(r0.saturating_sub(2), 0),
        ..src
    };
    luma_put(src, (2, 0), wh, (out, 0, 16), &mut []);
}

/// [`crate::simd::luma_vertical`] on x86-64.
pub(in crate::simd) fn luma_vertical(
    src: Src<'_>,
    c0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    let src = Src {
        origin: src.at(0, c0.saturating_sub(2)),
        ..src
    };
    luma_put(src, (0, 2), wh, (out, 0, 16), &mut []);
}

/// [`crate::simd::luma_centre`] on x86-64.
pub(in crate::simd) fn luma_centre(src: Src<'_>, wh: (usize, usize), out: &mut [u8; 256]) {
    luma_put(src, (2, 2), wh, (out, 0, 16), &mut []);
}

/// [`crate::simd::luma_quarter`] on x86-64.
pub(in crate::simd) fn luma_quarter(
    src: Src<'_>,
    (fx, fy): (i32, i32),
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    let to = (&mut out[..], 0, 16);
    if fx == 0 || fy == 0 {
        luma_put(src, (fx, fy), wh, to, &mut []);
    } else {
        luma_put(src, (fx, fy), wh, to, &mut [0; 256]);
    }
}

/// [`crate::simd::luma_put`] on x86-64.
pub(in crate::simd) fn luma_put(
    src: Src<'_>,
    fractions: (i32, i32),
    (w, h): (usize, usize),
    to: To<'_>,
    half: &mut [u8],
) -> bool {
    // SAFETY: `sized` needs SSSE3, which `has_ssse3` said the processor has before the caller
    // came here.
    unsafe {
        match (w, h) {
            (16, _) => sized::<16, 16, 21>(src, fractions, h, to, half),
            (8, _) => sized::<8, 16, 21>(src, fractions, h, to, half),
            (_, 4) => sized::<4, 4, 9>(src, fractions, h, to, half),
            _ => sized::<4, 16, 21>(src, fractions, h, to, half),
        }
    }
}

/// [`luma_put`] for a block `W` wide, `H` high at most and predicted from `N` rows: one body for
/// the heights a width comes in, which cost more in room in the instruction cache than they save
/// in counting. Where the plane doesn't hold all `N`, they are copied first.
#[target_feature(enable = "ssse3")]
fn sized<const W: usize, const H: usize, const N: usize>(
    src: Src<'_>,
    fractions: (i32, i32),
    h: usize,
    (plane, first, stride): To<'_>,
    half: &mut [u8],
) -> bool {
    let Some(rows) = held::<N, 24>(src) else {
        let copy = copied(src);
        let to = (plane, first, stride);
        return held::<N, 24>(of_copy(&copy)).is_some()
            && sized::<W, H, N>(of_copy(&copy), fractions, h, to, half);
    };
    let Some(mut to) = Window::<W, H>::new(plane, first, stride) else {
        return false;
    };
    filtered(&rows, fractions, h, &mut to, half);
    true
}

/// The samples at `fractions` of a block from its rows: a half sample is averaged with a whole
/// one in the registers it was made from, and with another half sample from `half`, where that
/// was put: read back from the plane, it would wait for the plane's own memory.
#[inline]
#[target_feature(enable = "ssse3")]
fn filtered<const W: usize, const H: usize, const N: usize>(
    rows: &Rows<'_, N, 24>,
    (fx, fy): (i32, i32),
    h: usize,
    to: &mut Window<'_, W, H>,
    half: &mut [u8],
) {
    let (row, column) = (2 + usize::from(fy == 3), 2 + usize::from(fx == 3));
    match (fx, fy) {
        (1, 0) => horizontal::<W, H, N, BEFORE>(rows, 2, h, to, half),
        (2, 0) => horizontal::<W, H, N, ALONE>(rows, 2, h, to, half),
        (3, 0) => horizontal::<W, H, N, AFTER>(rows, 2, h, to, half),
        (0, 1) => vertical::<W, H, N, BEFORE>(rows, 2, h, to, half),
        (0, 2) => vertical::<W, H, N, ALONE>(rows, 2, h, to, half),
        (0, _) => vertical::<W, H, N, AFTER>(rows, 2, h, to, half),
        (2, 2) => centre(rows, h, to),
        _ => {
            if let Some(mut first) = Window::<W, H>::new(&mut *half, 0, 16) {
                if fx == 2 || fy == 2 {
                    centre(rows, h, &mut first);
                } else {
                    horizontal::<W, H, N, ALONE>(rows, row, h, &mut first, &[]);
                }
            }
            if fx == 2 {
                horizontal::<W, H, N, OVER>(rows, row, h, to, half);
            } else {
                vertical::<W, H, N, OVER>(rows, column, h, to, half);
            }
        }
    }
}

/// [`crate::simd::average`] on x86-64.
pub(in crate::simd) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    // SAFETY: the kernel needs SSE2, which `has_sse2` said the processor has before the caller
    // came here.
    unsafe {
        match wh.0 {
            16 => average_sse2::<16>(out, other, wh.1),
            8 => average_sse2::<8>(out, other, wh.1),
            _ => average_sse2::<4>(out, other, wh.1),
        }
    }
}

/// The means of the eight bytes of `x` and of `z`, each rounded up.
#[inline(always)]
pub(in crate::simd) fn mean_word(x: u64, z: u64) -> u64 {
    // SAFETY: `mean_word_sse2` needs SSE2, which every x86-64 processor has.
    unsafe { mean_word_sse2(x, z) }
}

/// [`mean_word`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn mean_word_sse2(x: u64, z: u64) -> u64 {
    let [x, z] = [x, z].map(|v| _mm_cvtsi64_si128(v as i64));
    _mm_cvtsi128_si64(_mm_avg_epu8(x, z)) as u64
}

/// [`crate::simd::chroma_bilinear`] on x86-64.
pub(in crate::simd) fn chroma_bilinear(
    src: Src<'_>,
    weights: [u16; 4],
    wh: (usize, usize),
    out: &mut [u8; 64],
) {
    // SAFETY: as for `average`.
    unsafe {
        match wh.0 {
            8 => chroma_bilinear_sse2::<8>(src, weights, wh.1, out),
            4 => chroma_bilinear_sse2::<4>(src, weights, wh.1, out),
            _ => chroma_bilinear_sse2::<2>(src, weights, wh.1, out),
        }
    }
}

/// The first 16 bytes of `bytes`, zeros past its end: a filter's last row in a reference
/// plane may need fewer than 16 at the plane's end.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn load16(bytes: &[u8]) -> __m128i {
    let mut part = [0u8; 16];
    let b = match bytes.first_chunk::<16>() {
        Some(b) => b,
        None => {
            for (d, &s) in part.iter_mut().zip(bytes) {
                *d = s;
            }
            &part
        }
    };
    // SAFETY: the load reads the 16 bytes of an array of 16.
    unsafe { _mm_loadu_si128(b.as_ptr().cast::<__m128i>()) }
}

/// Stores the first `W` bytes of `v` (16, 8, 4 or 2) at the start of `row`.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn store<const W: usize>(row: &mut [u8], v: __m128i) {
    if W >= 16 {
        if let Some(d) = row.first_chunk_mut::<16>() {
            // SAFETY: the store writes the 16 bytes of an array of 16.
            unsafe { _mm_storeu_si128(d.as_mut_ptr().cast::<__m128i>(), v) };
        }
    } else if W == 8 {
        if let Some(d) = row.first_chunk_mut::<8>() {
            // SAFETY: the store writes the 8 bytes of an array of 8.
            unsafe { _mm_storel_epi64(d.as_mut_ptr().cast::<__m128i>(), v) };
        }
    } else {
        let bytes = _mm_cvtsi128_si32(v).to_le_bytes();
        if let (Some(d), Some(s)) = (row.first_chunk_mut::<W>(), bytes.first_chunk::<W>()) {
            *d = *s;
        }
    }
}

/// The 6-tap sums (8-241) `a - 5b + 20c + 20d - 5e + f` of 8 lanes from its samples in pairs of
/// bytes: `a` and `f`, `b` and `e`, `c` and `d` side by side. A pair's products add to at most
/// 10,200 and at least -2,550, so nothing saturates, and every sum fits 16 bits.
#[inline]
#[target_feature(enable = "ssse3")]
fn sum6([af, be, cd]: [__m128i; 3]) -> __m128i {
    let ends = _mm_maddubs_epi16(af, _mm_set1_epi8(1));
    let next = _mm_maddubs_epi16(be, _mm_set1_epi8(-5));
    let inner = _mm_maddubs_epi16(cd, _mm_set1_epi8(20));
    _mm_add_epi16(_mm_add_epi16(ends, next), inner)
}

/// The 6-tap sums along a row of the 8 samples from the low 13 bytes of `v`, unrounded.
#[inline]
#[target_feature(enable = "ssse3")]
fn row_sums(v: __m128i) -> __m128i {
    let af = _mm_setr_epi8(0, 5, 1, 6, 2, 7, 3, 8, 4, 9, 5, 10, 6, 11, 7, 12);
    let be = _mm_setr_epi8(1, 4, 2, 5, 3, 6, 4, 7, 5, 8, 6, 9, 7, 10, 8, 11);
    let cd = _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10);
    sum6([
        _mm_shuffle_epi8(v, af),
        _mm_shuffle_epi8(v, be),
        _mm_shuffle_epi8(v, cd),
    ])
}

/// Stores a row of a block: the half samples of the sums `half` (8 lanes and the 8 after),
/// averaged as `M` says with the whole sample `before` or `after` each, or with `over`'s.
#[inline]
#[target_feature(enable = "ssse3")]
fn put<const W: usize, const H: usize, const M: u8>(
    (to, i): (&mut Window<'_, W, H>, usize),
    over: &[u8],
    [low, high]: [__m128i; 2],
    [before, after]: [__m128i; 2],
) {
    let v = _mm_packus_epi16(round5(low), round5(high));
    let v = match M {
        BEFORE => _mm_avg_epu8(v, before),
        AFTER => _mm_avg_epu8(v, after),
        OVER => _mm_avg_epu8(v, reg(over.as_chunks().0.get(i).unwrap_or(&[0; 16]))),
        _ => v,
    };
    lay(to, i, v);
}

/// The first `W` samples of `v` (16, 8, 4 or 2) as row `i` of `to`.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn lay<const W: usize, const H: usize>(to: &mut Window<'_, W, H>, i: usize, v: __m128i) {
    if W >= 16 {
        to.put(i, 0, bytes(v));
    } else if W == 8 {
        to.put(i, 0, _mm_cvtsi128_si64(v).to_le_bytes());
    } else if let Some(row) = _mm_cvtsi128_si32(v).to_le_bytes().first_chunk::<W>() {
        to.put(i, 0, *row);
    }
}

/// A half sample (8-243) of each 16-bit sum, before narrowing: `(sum + 16) >> 5`, which the
/// saturating narrowing then clips to 0 to 255.
#[inline]
#[target_feature(enable = "sse2")]
fn round5(sum: __m128i) -> __m128i {
    _mm_srai_epi16::<5>(_mm_add_epi16(sum, _mm_set1_epi16(16)))
}

/// Row `i` of `rows`: its first 16 samples and, for a block 16 wide, the 16 from its ninth.
#[inline]
#[target_feature(enable = "sse2")]
fn both<const W: usize, const N: usize>(rows: &Rows<'_, N, 24>, i: usize) -> [__m128i; 2] {
    let low = reg(&rows.part(i, 0));
    [low, if W >= 16 { reg(&rows.part(i, 8)) } else { low }]
}

/// The 6-tap sums along a row [`both`] gave: of its first 8 samples and, for a block 16 wide,
/// of the 8 after.
#[inline]
#[target_feature(enable = "ssse3")]
fn row_sums_of<const W: usize>([low, high]: [__m128i; 2]) -> [__m128i; 2] {
    let sums = row_sums(low);
    [sums, if W >= 16 { row_sums(high) } else { sums }]
}

/// The half samples along the rows of `rows` from `r0`, averaged as `M` says: 8 samples of a row
/// from 16 bytes, twice for 16.
#[target_feature(enable = "ssse3")]
fn horizontal<const W: usize, const H: usize, const N: usize, const M: u8>(
    rows: &Rows<'_, N, 24>,
    r0: usize,
    h: usize,
    to: &mut Window<'_, W, H>,
    over: &[u8],
) {
    for i in 0..h.min(H) {
        let row = both::<W, N>(rows, r0 + i);
        let [low, high] = row;
        let whole = [
            _mm_unpacklo_epi64(_mm_srli_si128::<2>(low), _mm_srli_si128::<2>(high)),
            _mm_unpacklo_epi64(_mm_srli_si128::<3>(low), _mm_srli_si128::<3>(high)),
        ];
        put::<W, H, M>((to, i), over, row_sums_of::<W>(row), whole);
    }
}

/// The half samples down the columns of `rows` from `c0`, averaged as `M` says: six rows' samples
/// in pairs, two rows to a pair, each half summed down. Five of the six rows are the row above's.
#[target_feature(enable = "ssse3")]
fn vertical<const W: usize, const H: usize, const N: usize, const M: u8>(
    rows: &Rows<'_, N, 24>,
    c0: usize,
    h: usize,
    to: &mut Window<'_, W, H>,
    over: &[u8],
) {
    let z = _mm_setzero_si128();
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = reg(&rows.part(i, c0));
    }
    for i in 0..h.min(H) {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = reg(&rows.part(5 + i, c0));
        let low = sum6([
            _mm_unpacklo_epi8(a, f),
            _mm_unpacklo_epi8(b, e),
            _mm_unpacklo_epi8(c, d),
        ]);
        let high = if W >= 16 {
            sum6([
                _mm_unpackhi_epi8(a, f),
                _mm_unpackhi_epi8(b, e),
                _mm_unpackhi_epi8(c, d),
            ])
        } else {
            low
        };
        put::<W, H, M>((to, i), over, [low, high], [c, d]);
    }
}

/// The second pass of the centre samples (8-245) for 4 lanes of six rows' 16-bit sums: the
/// outer pair's sum interleaved with the next pair's, and the inner pair's with ones, each
/// multiplied and added in 32 bits: `(a + f) - 5 (b + e) + 20 (c + d) + 512`, then `>> 10`.
#[inline]
#[target_feature(enable = "sse2")]
fn centre_lanes(outer: __m128i, inner: __m128i) -> __m128i {
    let sum = _mm_add_epi32(
        _mm_madd_epi16(outer, _mm_set1_epi32((-5 << 16) | 1)),
        _mm_madd_epi16(inner, _mm_set1_epi32((512 << 16) | 20)),
    );
    _mm_srai_epi32::<10>(sum)
}

/// The centre samples of 8 lanes from six rows of 16-bit sums, as 16-bit results. A sum is from
/// -2,550 to 10,710, so two added stay in 16 bits.
#[inline]
#[target_feature(enable = "sse2")]
fn centre8([a, b, c, d, e, f]: [__m128i; 6]) -> __m128i {
    let (af, be, cd) = (
        _mm_add_epi16(a, f),
        _mm_add_epi16(b, e),
        _mm_add_epi16(c, d),
    );
    let one = _mm_set1_epi16(1);
    let low = centre_lanes(_mm_unpacklo_epi16(af, be), _mm_unpacklo_epi16(cd, one));
    let high = centre_lanes(_mm_unpackhi_epi16(af, be), _mm_unpackhi_epi16(cd, one));
    // The results are from -2,000 to 2,000 or so: the narrowing saturates nothing.
    _mm_packs_epi32(low, high)
}

/// The centre half samples: the row sums of each row, and the sums down six of them, five of
/// which are the row above's, kept from one row to the next.
#[target_feature(enable = "ssse3")]
fn centre<const W: usize, const H: usize, const N: usize>(
    rows: &Rows<'_, N, 24>,
    h: usize,
    to: &mut Window<'_, W, H>,
) {
    let z = [_mm_setzero_si128(); 2];
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = row_sums_of::<W>(both::<W, N>(rows, i));
    }
    for i in 0..h.min(H) {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = row_sums_of::<W>(both::<W, N>(rows, 5 + i));
        let [[al, ah], [bl, bh], [cl, ch], [dl, dh], [el, eh], [fl, fh]] = [a, b, c, d, e, f];
        let l = centre8([al, bl, cl, dl, el, fl]);
        let hi = if W >= 16 {
            centre8([ah, bh, ch, dh, eh, fh])
        } else {
            l
        };
        lay(to, i, _mm_packus_epi16(l, hi));
    }
}

/// [`average`] with SSE2: rounding means of bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn average_sse2<const W: usize>(out: &mut [u8; 256], other: &[u8; 256], h: usize) {
    for (o, p) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<16>().0)
        .take(h)
    {
        let v = _mm_avg_epu8(load16(o), load16(p));
        store::<W>(o, v);
    }
}

/// A row's 8 samples and the 8 a column on, widened to 16 bits: the two corners a chroma
/// sample's row gives.
#[inline]
#[target_feature(enable = "sse2")]
fn corners(row: &[u8]) -> [__m128i; 2] {
    let z = _mm_setzero_si128();
    let v = load16(row);
    [
        _mm_unpacklo_epi8(v, z),
        _mm_unpacklo_epi8(_mm_srli_si128::<1>(v), z),
    ]
}

/// [`chroma_bilinear`] with SSE2: each corner's 8 samples widened, weighted and summed in 16
/// bits, then `(sum + 32) >> 6`. A row's lower corners are the next row's upper ones, kept
/// widened; and where the lower corners' weights are both 0, as at a vector with no vertical
/// fraction, their products are left out, being 0.
#[inline]
#[target_feature(enable = "sse2")]
fn chroma_bilinear_sse2<const W: usize>(
    src: Src<'_>,
    weights: [u16; 4],
    h: usize,
    out: &mut [u8; 64],
) {
    let [wa, wb, wc, wd] = weights.map(|x| _mm_set1_epi16(x as i16));
    let half = _mm_set1_epi16(32);
    let mut lines = src.lines(0, 0);
    let rows = out.as_chunks_mut::<8>().0.iter_mut().take(h);
    let narrow = |sum: __m128i| {
        let v = _mm_srli_epi16::<6>(_mm_add_epi16(sum, half));
        _mm_packus_epi16(v, v)
    };
    if weights[2] == 0 && weights[3] == 0 {
        for o in rows {
            let [a, b] = corners(lines.row());
            let top = _mm_add_epi16(_mm_mullo_epi16(a, wa), _mm_mullo_epi16(b, wb));
            store::<W>(o, narrow(top));
        }
        return;
    }
    let [mut c, mut d] = corners(lines.row());
    for o in rows {
        let [a, b] = [c, d];
        [c, d] = corners(lines.row());
        let sum = _mm_add_epi16(
            _mm_add_epi16(_mm_mullo_epi16(a, wa), _mm_mullo_epi16(b, wb)),
            _mm_add_epi16(_mm_mullo_epi16(c, wc), _mm_mullo_epi16(d, wd)),
        );
        store::<W>(o, narrow(sum));
    }
}
