//! Interpolation with SSE4.1 ([`crate::simd`] says how each filter is exact). A block is taken
//! in strips of 16, 8, 4 and 2 columns, whose width is known as the code is compiled, down
//! every line of one before the next: each line takes one check and one load.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_and_si128, _mm_blend_epi16, _mm_cvtsi32_si128,
    _mm_loadu_si128, _mm_madd_epi16, _mm_maddubs_epi16, _mm_packus_epi32, _mm_set1_epi16,
    _mm_set1_epi32, _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_slli_epi32,
    _mm_sra_epi32, _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

use super::{Word, first, load, pair, put};
use crate::inter::interp::{Source, strips};

/// The 16 bytes of an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_bytes(v: &[u8; 16]) -> __m128i {
    // SAFETY: the load reads the 16 bytes of an array of 16.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// Each two taps, which 8 bits hold, side by side in every pair of bytes: four pairs, the
/// first two zeros for four taps.
#[inline]
#[target_feature(enable = "sse4.1")]
fn byte_pairs<const N: usize>(taps: &[i16; N]) -> [__m128i; 4] {
    let mut out = [_mm_setzero_si128(); 4];
    for (o, &[a, b]) in out.iter_mut().skip(4 - N / 2).zip(taps.as_chunks::<2>().0) {
        *o = _mm_set1_epi16((a & 0xFF) | b << 8);
    }
    out
}

/// Each two taps side by side in every pair of 16-bit numbers, likewise.
#[inline]
#[target_feature(enable = "sse4.1")]
fn word_pairs<const N: usize>(taps: &[i16; N]) -> [__m128i; 4] {
    let mut out = [_mm_setzero_si128(); 4];
    for (o, &[a, b]) in out.iter_mut().skip(4 - N / 2).zip(taps.as_chunks::<2>().0) {
        *o = pair(a, b);
    }
    out
}

/// The lines of `src` from column `x` on, as long as they last.
#[inline(always)]
fn rows<'a, T>(src: Source<'a, T>, x: usize) -> impl Iterator<Item = &'a [T]> {
    src.from(0, x).chunks(src.stride.max(1))
}

/// The lines of `out`, `w` across, from column `x` on.
#[inline(always)]
fn places<const L: usize>(
    out: &mut [i16],
    w: usize,
    x: usize,
) -> impl Iterator<Item = &mut [i16; L]> {
    out.chunks_exact_mut(w)
        .filter_map(move |l| l.get_mut(x..)?.first_chunk_mut::<L>())
}

/// The first numbers of `$line` where they lie, as a copy would have each load wait for two
/// stores; or in `$copy`, with zeros after them, if it has fewer.
macro_rules! whole {
    ($line:expr, $copy:ident) => {
        match $line.first_chunk() {
            Some(near) => near,
            None => {
                $copy = first($line, 0);
                &$copy
            }
        }
    };
}

/// [`crate::simd::across_bytes`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn across_bytes<const N: usize>(
    src: Source<'_, u8>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    let pairs = byte_pairs(taps);
    strips!(w, x, L => {
        for (out, line) in places::<L>(out, w, x).zip(rows(src, x)).take(h) {
            if L <= 8 {
                let low = across_eight::<N>(load_bytes(&first(line, 0)), &pairs);
                put(out, low, low);
                continue;
            }
            let copy;
            let near: &[u8; 32] = whole!(line, copy);
            let [low, high] = [near.first_chunk::<16>(), near[8..].first_chunk::<16>()];
            if let (Some(low), Some(high)) = (low, high) {
                let [low, high] = [low, high].map(|v| across_eight::<N>(load_bytes(v), &pairs));
                put(out, low, high);
            }
        }
    });
}

/// The sums for the eight places the bytes `v` begin at.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across_eight<const N: usize>(v: __m128i, pairs: &[__m128i; 4]) -> __m128i {
    let [a, b, c, d] = *pairs;
    // For each place, the bytes the last four taps take, by twos.
    let (p, q) = if N == 4 {
        (
            _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8),
            _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10),
        )
    } else {
        (
            _mm_setr_epi8(4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12),
            _mm_setr_epi8(6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14),
        )
    };
    let sum = _mm_add_epi16(
        _mm_maddubs_epi16(_mm_shuffle_epi8(v, p), c),
        _mm_maddubs_epi16(_mm_shuffle_epi8(v, q), d),
    );
    if N == 4 {
        return sum;
    }
    let p = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
    let q = _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10);
    let more = _mm_add_epi16(
        _mm_maddubs_epi16(_mm_shuffle_epi8(v, p), a),
        _mm_maddubs_epi16(_mm_shuffle_epi8(v, q), b),
    );
    _mm_add_epi16(sum, more)
}

/// [`crate::simd::across_words`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn across_words<const N: usize>(
    src: Source<'_, u16>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    let (pairs, shift) = (word_pairs(taps), _mm_cvtsi32_si128(shift as i32));
    strips!(w, x, L => {
        for (out, line) in places::<L>(out, w, x).zip(rows(src, x)).take(h) {
            if L <= 8 {
                let copy;
                let near = whole!(line, copy);
                let low = across_eight_words::<N>(near, &pairs, shift);
                put(out, low, low);
                continue;
            }
            let copy;
            let near: &[u16; 32] = whole!(line, copy);
            if let (Some(low), Some(high)) = (near.first_chunk(), near[8..].first_chunk()) {
                let [low, high] =
                    [low, high].map(|near| across_eight_words::<N>(near, &pairs, shift));
                put(out, low, high);
            }
        }
    });
}

/// The sums for the eight places the numbers `near` begin at, shifted down by `shift`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across_eight_words<const N: usize>(
    near: &[u16; 16],
    pairs: &[__m128i; 4],
    shift: __m128i,
) -> __m128i {
    let from = |i: usize| {
        let eight = near.get(i..).and_then(|n| n.first_chunk::<8>());
        eight.map_or(_mm_setzero_si128(), |n| load(&n.map(|v| v as i16)))
    };
    let [a, b, c, d] = *pairs;
    // Pairs of neighbours as they lie: the sums for the even places, or the odd ones.
    let sums = |odd: usize| {
        let k = odd + N - 4;
        let sum = _mm_add_epi32(_mm_madd_epi16(from(k), c), _mm_madd_epi16(from(k + 2), d));
        let sum = if N == 4 {
            sum
        } else {
            let more = _mm_add_epi32(
                _mm_madd_epi16(from(odd), a),
                _mm_madd_epi16(from(odd + 2), b),
            );
            _mm_add_epi32(sum, more)
        };
        _mm_sra_epi32(sum, shift)
    };
    // The low halves of each, side by side.
    _mm_blend_epi16::<0b1010_1010>(sums(0), _mm_slli_epi32::<16>(sums(1)))
}

/// The last eight lines read, the newest last; of four taps only the last four are used.
type Near = [__m128i; 8];

/// `near` with the oldest line gone and `new` read.
#[inline]
#[target_feature(enable = "sse4.1")]
fn next([_, b, c, d, e, f, g, h]: Near, new: __m128i) -> Near {
    [b, c, d, e, f, g, h, new]
}

/// [`crate::simd::down_bytes`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn down_bytes<const N: usize>(
    src: Source<'_, u8>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    let pairs = byte_pairs(taps);
    strips!(w, x, L => {
        let mut lines = rows(src, x);
        let mut near = [_mm_setzero_si128(); 8];
        for line in lines.by_ref().take(N - 1) {
            near = next(near, load_bytes(&first(line, 0)));
        }
        for (out, line) in places::<L>(out, w, x).zip(lines).take(h) {
            near = next(near, load_bytes(&first(line, 0)));
            let low = byte_sums::<N, false>(&near, &pairs);
            let high = if L > 8 {
                byte_sums::<N, true>(&near, &pairs)
            } else {
                low
            };
            put(out, low, high);
        }
    });
}

/// The sums of the first eight bytes of the lines `near`, or if `HIGH` the last, times the taps
/// in `pairs`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn byte_sums<const N: usize, const HIGH: bool>(near: &Near, pairs: &[__m128i; 4]) -> __m128i {
    let products = |a: __m128i, b: __m128i, pair: __m128i| {
        let beside = if HIGH {
            _mm_unpackhi_epi8(a, b)
        } else {
            _mm_unpacklo_epi8(a, b)
        };
        _mm_maddubs_epi16(beside, pair)
    };
    let ([a, b, c, d, e, f, g, h], [ab, cd, ef, gh]) = (*near, *pairs);
    let sum = _mm_add_epi16(products(e, f, ef), products(g, h, gh));
    if N == 4 {
        return sum;
    }
    _mm_add_epi16(sum, _mm_add_epi16(products(a, b, ab), products(c, d, cd)))
}

/// [`crate::simd::down_words`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn down_words<T: Word, const N: usize>(
    src: Source<'_, T>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    let (pairs, shift) = (word_pairs(taps), _mm_cvtsi32_si128(shift as i32));
    strips!(w, x, L => {
        // Sixteen columns take twice the registers there are, so they go as twice eight.
        for x in (x..x + L).step_by(8) {
            let mut lines = rows(src, x);
            let mut near = [_mm_setzero_si128(); 8];
            for line in lines.by_ref().take(N - 1) {
                near = next(near, load(&T::signed(first(line, 0))));
            }
            for (out, line) in out.chunks_exact_mut(w).zip(lines).take(h) {
                near = next(near, load(&T::signed(first(line, 0))));
                let low = word_sums::<N, false>(&near, &pairs, shift);
                let high = if L > 4 {
                    word_sums::<N, true>(&near, &pairs, shift)
                } else {
                    low
                };
                // The low halves, not saturated: as the twin cuts them.
                let kept = _mm_set1_epi32(0xFFFF);
                let sums = _mm_packus_epi32(_mm_and_si128(low, kept), _mm_and_si128(high, kept));
                let out = out.get_mut(x..).unwrap_or_default();
                if L >= 8 {
                    if let Some(out) = out.first_chunk_mut::<8>() {
                        put(out, sums, sums);
                    }
                } else if let Some(out) = out.first_chunk_mut::<L>() {
                    put(out, sums, sums);
                }
            }
        }
    });
}

/// The sums in 32 bits, shifted down by `shift`, of the first four numbers of the lines
/// `near`, or if `HIGH` the last, times the taps in `pairs`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn word_sums<const N: usize, const HIGH: bool>(
    near: &Near,
    pairs: &[__m128i; 4],
    shift: __m128i,
) -> __m128i {
    let products = |a: __m128i, b: __m128i, pair: __m128i| {
        let beside = if HIGH {
            _mm_unpackhi_epi16(a, b)
        } else {
            _mm_unpacklo_epi16(a, b)
        };
        _mm_madd_epi16(beside, pair)
    };
    let ([a, b, c, d, e, f, g, h], [ab, cd, ef, gh]) = (*near, *pairs);
    let sum = _mm_add_epi32(products(e, f, ef), products(g, h, gh));
    let sum = if N == 4 {
        sum
    } else {
        let more = _mm_add_epi32(products(a, b, ab), products(c, d, cd));
        _mm_add_epi32(sum, more)
    };
    _mm_sra_epi32(sum, shift)
}
