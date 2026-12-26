//! Inter prediction's interpolation with SSE2 ([`crate::simd`] says how each is exact).

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_avg_epu8, _mm_cvtsi128_si32, _mm_loadu_si128,
    _mm_madd_epi16, _mm_mullo_epi16, _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi16,
    _mm_set1_epi32, _mm_setzero_si128, _mm_slli_epi16, _mm_srai_epi16, _mm_srai_epi32,
    _mm_srli_epi16, _mm_srli_si128, _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi16,
    _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

use super::deblock::reg;
use super::rows::{Checked, Cut, Rows};
use crate::mc::interp::Src;

/// Runs a kernel compiled for the block's size on rows checked once, and returns, where the
/// plane holds them all.
macro_rules! sized {
    ($kernel:expr, $rows:ty, $src:ident, $out:ident) => {
        if let Some(rows) = <$rows>::of($src) {
            return $kernel(rows, 0, $out);
        }
    };
}

/// The rows of a block: `H`, or `h` where `H` is 0.
#[inline(always)]
fn height<const H: usize>(h: usize) -> usize {
    if H == 0 { h } else { H }
}

/// [`crate::simd::luma_horizontal`] on x86-64.
pub(in crate::simd) fn luma_horizontal(
    src: Src<'_>,
    r0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    let src = Src {
        origin: src.at(r0, 0),
        ..src
    };
    // SAFETY: the functions need SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe {
        match wh {
            (16, 16) => sized!(luma_horizontal_sse2::<16, 16>, Checked<16, true>, src, out),
            (16, 8) => sized!(luma_horizontal_sse2::<16, 8>, Checked<8, true>, src, out),
            (8, 16) => sized!(luma_horizontal_sse2::<8, 16>, Checked<16, false>, src, out),
            (8, 8) => sized!(luma_horizontal_sse2::<8, 8>, Checked<8, false>, src, out),
            (4, 4) => sized!(luma_horizontal_sse2::<4, 4>, Checked<4, false>, src, out),
            _ => {}
        }
        let rows = Cut::of(src.lines(0, 0));
        match wh.0 {
            16 => luma_horizontal_sse2::<16, 0>(rows, wh.1, out),
            8 => luma_horizontal_sse2::<8, 0>(rows, wh.1, out),
            _ => luma_horizontal_sse2::<4, 0>(rows, wh.1, out),
        }
    }
}

/// [`crate::simd::luma_vertical`] on x86-64.
pub(in crate::simd) fn luma_vertical(
    src: Src<'_>,
    c0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    let src = Src {
        origin: src.at(0, c0),
        ..src
    };
    // SAFETY: as for `luma_horizontal`.
    unsafe {
        match wh {
            (16, 16) => sized!(luma_vertical_sse2::<16, 16>, Checked<21, false>, src, out),
            (16, 8) => sized!(luma_vertical_sse2::<16, 8>, Checked<13, false>, src, out),
            (8, 16) => sized!(luma_vertical_sse2::<8, 16>, Checked<21, false>, src, out),
            (8, 8) => sized!(luma_vertical_sse2::<8, 8>, Checked<13, false>, src, out),
            (4, 4) => sized!(luma_vertical_sse2::<4, 4>, Checked<9, false>, src, out),
            _ => {}
        }
        let rows = Cut::of(src.lines(0, 0));
        match wh.0 {
            16 => luma_vertical_sse2::<16, 0>(rows, wh.1, out),
            8 => luma_vertical_sse2::<8, 0>(rows, wh.1, out),
            _ => luma_vertical_sse2::<4, 0>(rows, wh.1, out),
        }
    }
}

/// [`crate::simd::luma_centre`] on x86-64.
pub(in crate::simd) fn luma_centre(src: Src<'_>, wh: (usize, usize), out: &mut [u8; 256]) {
    // SAFETY: as for `luma_horizontal`.
    unsafe {
        match wh {
            (16, 16) => sized!(luma_centre_sse2::<16, 16>, Checked<21, true>, src, out),
            (16, 8) => sized!(luma_centre_sse2::<16, 8>, Checked<13, true>, src, out),
            (8, 16) => sized!(luma_centre_sse2::<8, 16>, Checked<21, false>, src, out),
            (8, 8) => sized!(luma_centre_sse2::<8, 8>, Checked<13, false>, src, out),
            (4, 4) => sized!(luma_centre_sse2::<4, 4>, Checked<9, false>, src, out),
            _ => {}
        }
        let rows = Cut::of(src.lines(0, 0));
        match wh.0 {
            16 => luma_centre_sse2::<16, 0>(rows, wh.1, out),
            8 => luma_centre_sse2::<8, 0>(rows, wh.1, out),
            _ => luma_centre_sse2::<4, 0>(rows, wh.1, out),
        }
    }
}

/// [`crate::simd::average`] on x86-64.
pub(in crate::simd) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    // SAFETY: as for `luma_horizontal`.
    unsafe {
        match wh.0 {
            16 => average_sse2::<16>(out, other, wh.1),
            8 => average_sse2::<8>(out, other, wh.1),
            _ => average_sse2::<4>(out, other, wh.1),
        }
    }
}

/// [`crate::simd::chroma_bilinear`] on x86-64.
pub(in crate::simd) fn chroma_bilinear(
    src: Src<'_>,
    weights: [u16; 4],
    wh: (usize, usize),
    out: &mut [u8; 64],
) {
    // SAFETY: as for `luma_horizontal`.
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
fn luma_horizontal_sse2<const W: usize, const H: usize>(
    mut rows: impl Rows,
    h: usize,
    out: &mut [u8; 256],
) {
    let block = out.as_chunks_mut::<16>().0.iter_mut().take(height::<H>(h));
    for (i, o) in block.enumerate() {
        let [low, high] = row_sums_of::<W>(&mut rows, i);
        store::<W>(o, _mm_packus_epi16(round5(low), round5(high)));
    }
}

/// Both halves of a row's 16 samples widened to 16 bits.
#[inline]
#[target_feature(enable = "sse2")]
fn widen(v: __m128i) -> [__m128i; 2] {
    let z = _mm_setzero_si128();
    [_mm_unpacklo_epi8(v, z), _mm_unpackhi_epi8(v, z)]
}

/// [`luma_vertical`] with SSE2: 16 samples of six rows widened, each half summed down. Five
/// of the six rows are the row above's, kept widened from one row to the next.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_vertical_sse2<const W: usize, const H: usize>(
    mut rows: impl Rows,
    h: usize,
    out: &mut [u8; 256],
) {
    let z = [_mm_setzero_si128(); 2];
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = widen(reg(&rows.low(i)));
    }
    let block = out.as_chunks_mut::<16>().0.iter_mut().take(height::<H>(h));
    for (i, o) in block.enumerate() {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = widen(reg(&rows.low(5 + i)));
        let [[al, ah], [bl, bh], [cl, ch], [dl, dh], [el, eh], [fl, fh]] = [a, b, c, d, e, f];
        let low = round5(sum6([al, bl, cl, dl, el, fl]));
        let high = if W >= 16 {
            round5(sum6([ah, bh, ch, dh, eh, fh]))
        } else {
            low
        };
        store::<W>(o, _mm_packus_epi16(low, high));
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

/// The 6-tap sums along row `i` of its first 8 samples and, for a block 16 wide, of the 8 after.
#[inline]
#[target_feature(enable = "sse2")]
fn row_sums_of<const W: usize>(rows: &mut impl Rows, i: usize) -> [__m128i; 2] {
    let low = row_sums(reg(&rows.low(i)));
    if W >= 16 {
        [low, row_sums(reg(&rows.high()))]
    } else {
        [low, low]
    }
}

/// [`luma_centre`] with SSE2: the row sums of each row of `src`, and the sums down six of
/// them, five of which are the row above's, kept from one row to the next.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_centre_sse2<const W: usize, const H: usize>(
    mut rows: impl Rows,
    h: usize,
    out: &mut [u8; 256],
) {
    let z = [_mm_setzero_si128(); 2];
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = row_sums_of::<W>(&mut rows, i);
    }
    let block = out.as_chunks_mut::<16>().0.iter_mut().take(height::<H>(h));
    for (i, o) in block.enumerate() {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = row_sums_of::<W>(&mut rows, 5 + i);
        let [[al, ah], [bl, bh], [cl, ch], [dl, dh], [el, eh], [fl, fh]] = [a, b, c, d, e, f];
        let l = centre8([al, bl, cl, dl, el, fl]);
        let hi = if W >= 16 {
            centre8([ah, bh, ch, dh, eh, fh])
        } else {
            l
        };
        store::<W>(o, _mm_packus_epi16(l, hi));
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
