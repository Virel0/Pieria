//! Inter prediction's interpolation with SSE2, a row at a time from wherever the rows come
//! and to wherever they go: each filter's arithmetic once ([`crate::simd`] says how each is
//! exact), run from a prediction's source to a prediction by [`super::mc`], and from a window
//! of the reference plane to a window of the picture's by the functions here, with nothing
//! asked of either plane's length row after row.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_avg_epu8, _mm_cvtsi32_si128, _mm_cvtsi128_si32, _mm_loadl_epi64,
    _mm_loadu_si128, _mm_mullo_epi16, _mm_packus_epi16, _mm_set1_epi16, _mm_setzero_si128,
    _mm_srli_epi16, _mm_srli_si128, _mm_storel_epi64, _mm_storeu_si128, _mm_unpacklo_epi8,
};

use super::mc::{centre8, round5, row_sums, sum6, widen};
use crate::simd::window::Window;

/// The half samples `b` (8-241, 8-243) of `h` rows: `row` gives a row's 16 bytes from the
/// sample two before the block's first and, where `wide`, the 16 from eight on (anything
/// otherwise); `put` takes each row's 16 samples, of which a block 8 or 4 wide uses the first.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn horizontal_rows(
    h: usize,
    wide: bool,
    mut row: impl FnMut(usize) -> [__m128i; 2],
    mut put: impl FnMut(usize, __m128i),
) {
    for y in 0..h {
        let [first, after] = row(y);
        let low = round5(row_sums(first));
        let high = if wide { round5(row_sums(after)) } else { low };
        put(y, _mm_packus_epi16(low, high));
    }
}

/// The half samples `h` (8-242, 8-244) of `h` rows: `row` gives the 16 samples of each of the
/// `h + 5` rows from two above the block; each half of the six rows widened and summed down.
/// Five of the six are the row above's, kept widened from one row to the next.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn vertical_rows(
    h: usize,
    wide: bool,
    mut row: impl FnMut(usize) -> __m128i,
    mut put: impl FnMut(usize, __m128i),
) {
    let z = [_mm_setzero_si128(); 2];
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = widen(row(i));
    }
    for y in 0..h {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = widen(row(y + 5));
        let [[al, ah], [bl, bh], [cl, ch], [dl, dh], [el, eh], [fl, fh]] = [a, b, c, d, e, f];
        let low = round5(sum6([al, bl, cl, dl, el, fl]));
        let high = if wide {
            round5(sum6([ah, bh, ch, dh, eh, fh]))
        } else {
            low
        };
        put(y, _mm_packus_epi16(low, high));
    }
}

/// The centre half samples `j` (8-245) of `h` rows: `row` gives each of the `h + 5` rows as
/// [`horizontal_rows`] takes one; the row sums of each, and the sums down six of them, five
/// of which are the row above's, kept from one row to the next.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn centre_rows(
    h: usize,
    wide: bool,
    mut row: impl FnMut(usize) -> [__m128i; 2],
    mut put: impl FnMut(usize, __m128i),
) {
    let mut sums = |i: usize| {
        let [first, after] = row(i);
        let low = row_sums(first);
        if wide {
            [low, row_sums(after)]
        } else {
            [low, low]
        }
    };
    let z = [_mm_setzero_si128(); 2];
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = sums(i);
    }
    for y in 0..h {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = sums(y + 5);
        let [[al, ah], [bl, bh], [cl, ch], [dl, dh], [el, eh], [fl, fh]] = [a, b, c, d, e, f];
        let l = centre8([al, bl, cl, dl, el, fl]);
        let hi = if wide {
            centre8([ah, bh, ch, dh, eh, fh])
        } else {
            l
        };
        put(y, _mm_packus_epi16(l, hi));
    }
}

/// A row's 8 samples and the 8 a column on, widened to 16 bits: the two corners a chroma
/// sample's row gives.
#[inline]
#[target_feature(enable = "sse2")]
fn corners(v: __m128i) -> [__m128i; 2] {
    let z = _mm_setzero_si128();
    [
        _mm_unpacklo_epi8(v, z),
        _mm_unpacklo_epi8(_mm_srli_si128::<1>(v), z),
    ]
}

/// The chroma samples (8-266) of `h` rows with the bilinear filter's `weights`: `row` gives
/// the first 9 samples at least of each of the `h + 1` rows (of `h`, where the lower corners'
/// weights are both 0). Each corner's 8 samples are widened, weighted and summed in 16 bits,
/// then `(sum + 32) >> 6`. A row's lower corners are the next row's upper ones, kept widened;
/// and where the lower corners' weights are both 0, as at a vector with no vertical fraction,
/// their products are left out, being 0, and their row is not asked for.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn chroma_rows(
    h: usize,
    weights: [u16; 4],
    mut row: impl FnMut(usize) -> __m128i,
    mut put: impl FnMut(usize, __m128i),
) {
    let [wa, wb, wc, wd] = weights.map(|x| _mm_set1_epi16(x as i16));
    let half = _mm_set1_epi16(32);
    let narrow = |sum: __m128i| {
        let v = _mm_srli_epi16::<6>(_mm_add_epi16(sum, half));
        _mm_packus_epi16(v, v)
    };
    if weights[2] == 0 && weights[3] == 0 {
        for y in 0..h {
            let [a, b] = corners(row(y));
            let top = _mm_add_epi16(_mm_mullo_epi16(a, wa), _mm_mullo_epi16(b, wb));
            put(y, narrow(top));
        }
        return;
    }
    let [mut c, mut d] = corners(row(0));
    for y in 0..h {
        let [a, b] = [c, d];
        [c, d] = corners(row(y + 1));
        let sum = _mm_add_epi16(
            _mm_add_epi16(_mm_mullo_epi16(a, wa), _mm_mullo_epi16(b, wb)),
            _mm_add_epi16(_mm_mullo_epi16(c, wc), _mm_mullo_epi16(d, wd)),
        );
        put(y, narrow(sum));
    }
}

/// `M` bytes (16, 8 or 4, as the callers have them) in a register's first lanes, zeros in
/// the rest: one load of that many bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn lanes<const M: usize>(bytes: [u8; M]) -> __m128i {
    if let Some(b) = bytes.first_chunk::<16>() {
        // SAFETY: the load reads the 16 bytes of an array of 16.
        unsafe { _mm_loadu_si128(b.as_ptr().cast::<__m128i>()) }
    } else if let Some(b) = bytes.first_chunk::<8>() {
        // SAFETY: the load reads the 8 bytes of an array of 8.
        unsafe { _mm_loadl_epi64(b.as_ptr().cast::<__m128i>()) }
    } else if let Some(b) = bytes.first_chunk::<4>() {
        _mm_cvtsi32_si128(i32::from_le_bytes(*b))
    } else {
        let mut four = [0u8; 4];
        for (d, s) in four.iter_mut().zip(bytes) {
            *d = s;
        }
        _mm_cvtsi32_si128(i32::from_le_bytes(four))
    }
}

/// Writes the first `W` lanes of `v` (16, 8, 4 or 2) over row `y` of `to`, or where `mean`
/// their means, rounded up, with the samples there: one store of that many bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn deliver<const W: usize>(to: &mut Window<'_, W, W>, y: usize, v: __m128i, mean: bool) {
    let v = if mean {
        _mm_avg_epu8(v, lanes(to.row(y)))
    } else {
        v
    };
    match W {
        16 => {
            let mut all = [0u8; 16];
            // SAFETY: the store writes the 16 bytes of an array of 16.
            unsafe { _mm_storeu_si128(all.as_mut_ptr().cast::<__m128i>(), v) };
            to.put(y, 0, all);
        }
        8 => {
            let mut half = [0u8; 8];
            // SAFETY: the store writes the 8 bytes of an array of 8.
            unsafe { _mm_storel_epi64(half.as_mut_ptr().cast::<__m128i>(), v) };
            to.put(y, 0, half);
        }
        4 => to.put(y, 0, _mm_cvtsi128_si32(v).to_le_bytes()),
        _ => to.put(y, 0, (_mm_cvtsi128_si32(v) as u16).to_le_bytes()),
    }
}

/// A row of `from` as [`horizontal_rows`] takes one: its first 16 bytes and, for a block 16
/// wide, the 16 from byte 8.
#[inline]
#[target_feature(enable = "sse2")]
fn pair<const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    i: usize,
    wide: bool,
) -> [__m128i; 2] {
    let first = lanes(from.part::<16>(i, 0));
    if wide {
        [first, lanes(from.part::<16>(i, 8))]
    } else {
        [first, first]
    }
}

/// [`crate::simd::luma_to`]'s half samples `b` on x86-64, of rows `r0..r0 + W` of `from`,
/// into `to`. The processor must have SSE2.
#[inline(always)]
pub(in crate::simd) fn luma_h<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    r0: usize,
    mean: bool,
) {
    // SAFETY: the function needs SSE2, which `has_sse2` said the processor has before the
    // caller came here.
    unsafe { luma_h_sse2(from, to, r0, mean) }
}

/// [`luma_h`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_h_sse2<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    r0: usize,
    mean: bool,
) {
    let wide = W >= 16;
    horizontal_rows(
        W,
        wide,
        |y| pair(from, r0 + y, wide),
        |y, v| deliver(to, y, v, mean),
    );
}

/// [`crate::simd::luma_to`]'s half samples `h` on x86-64, of columns `c0..c0 + W` of `from`,
/// into `to`. The processor must have SSE2.
#[inline(always)]
pub(in crate::simd) fn luma_v<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    c0: usize,
    mean: bool,
) {
    // SAFETY: as for `luma_h`.
    unsafe { luma_v_sse2(from, to, c0, mean) }
}

/// [`luma_v`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_v_sse2<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    c0: usize,
    mean: bool,
) {
    vertical_rows(
        W,
        W >= 16,
        |i| lanes(from.part::<W>(i, c0)),
        |y, v| deliver(to, y, v, mean),
    );
}

/// [`crate::simd::luma_to`]'s centre half samples `j` on x86-64, into `to`. The processor
/// must have SSE2.
#[inline(always)]
pub(in crate::simd) fn luma_c<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    mean: bool,
) {
    // SAFETY: as for `luma_h`.
    unsafe { luma_c_sse2(from, to, mean) }
}

/// [`luma_c`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_c_sse2<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    mean: bool,
) {
    let wide = W >= 16;
    centre_rows(
        W,
        wide,
        |i| pair(from, i, wide),
        |y, v| deliver(to, y, v, mean),
    );
}

/// [`crate::simd::chroma_to`]'s samples on x86-64, with the bilinear filter's `weights`, into
/// `to`. The processor must have SSE2.
#[inline(always)]
pub(in crate::simd) fn chroma<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    weights: [u16; 4],
    mean: bool,
) {
    // SAFETY: as for `luma_h`.
    unsafe { chroma_sse2(from, to, weights, mean) }
}

/// [`chroma`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn chroma_sse2<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    weights: [u16; 4],
    mean: bool,
) {
    chroma_rows(
        W,
        weights,
        |i| lanes(from.part::<RW>(i, 0)),
        |y, v| deliver(to, y, v, mean),
    );
}
