//! Interpolation with SSE4.1 ([`crate::simd`] says how each filter is exact). A block is taken
//! in strips of 16, 8, 4 and 2 columns, whose width is known as the code is compiled, down
//! every line of one before the next: each line takes one check and one load.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_and_si128, _mm_blend_epi16, _mm_cvtsi32_si128,
    _mm_loadu_si128, _mm_madd_epi16, _mm_maddubs_epi16, _mm_packus_epi32, _mm_set1_epi16,
    _mm_set1_epi32, _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_slli_epi32,
    _mm_sra_epi32, _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

use super::{first, load, pair, put};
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

/// The samples of `src` from column `x` of each line on, to the end of what there is: a register
/// may take the start of the next line with a narrow block's.
#[inline(always)]
fn rows<'a, T>(src: Source<'a, T>, x: usize) -> impl Iterator<Item = &'a [T]> {
    let mut rest = src.from(0, x);
    std::iter::from_fn(move || {
        let line = rest;
        rest = rest.get(src.stride..).unwrap_or_default();
        Some(line)
    })
}

/// The lines of `out`, `w` across, from column `x` on.
#[inline(always)]
fn places<const L: usize>(
    out: &mut [i16],
    w: usize,
    x: usize,
) -> impl Iterator<Item = &mut [i16; L]> {
    let mut rest = out;
    std::iter::from_fn(move || {
        let (line, after) = std::mem::take(&mut rest).split_at_mut_checked(w)?;
        rest = after;
        line.get_mut(x..)?.first_chunk_mut::<L>()
    })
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

/// Numbers a filter down reads, a register of them at a time.
pub(in crate::simd) trait Line: Copy + Default {
    /// Whether they are bytes, whose sums 16 bits hold; the others' take 32.
    const BYTES: bool;

    /// The 16 bytes `line` begins with, zeros past its end.
    fn register(line: &[Self]) -> [i16; 8];
}

impl Line for u8 {
    const BYTES: bool = true;

    #[inline(always)]
    fn register(line: &[Self]) -> [i16; 8] {
        let mut out = [0; 8];
        let bytes: [Self; 16] = first(line, 0);
        for (to, &pair) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *to = i16::from_le_bytes(pair);
        }
        out
    }
}

impl Line for u16 {
    const BYTES: bool = false;

    #[inline(always)]
    fn register(line: &[Self]) -> [i16; 8] {
        // Samples of 10 bits are signed numbers too.
        first(line, 0).map(|v: Self| v as i16)
    }
}

impl Line for i16 {
    const BYTES: bool = false;

    #[inline(always)]
    fn register(line: &[Self]) -> [i16; 8] {
        first(line, 0)
    }
}

/// Two lines' numbers in turns: the first half of a register of each, and the second.
type Pair = [__m128i; 2];

/// [`crate::simd::down_bytes`] and [`crate::simd::down_words`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn down<T: Line, const N: usize>(
    src: Source<'_, T>,
    [w, h]: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    let by = if T::BYTES {
        byte_pairs(taps)
    } else {
        word_pairs(taps)
    };
    let shift = _mm_cvtsi32_si128(shift as i32);
    strips!(w, x, L => {
        if L == 16 && !T::BYTES {
            // Sixteen columns take twice the registers there are, so they go as twice eight.
            for x in [x, x + 8] {
                down_strip::<T, N, 8>(rows(src, x), places(out, w, x).take(h), &by, shift);
            }
        } else {
            down_strip::<T, N, L>(rows(src, x), places(out, w, x).take(h), &by, shift);
        }
    });
}

/// `L` columns of [`down`], each line laid beside the next once: the pairs of lines a filter
/// takes for one place are, but for the newest, those it took two places above.
#[inline]
#[target_feature(enable = "sse4.1")]
fn down_strip<'a, 'b, T: Line + 'a, const N: usize, const L: usize>(
    mut lines: impl Iterator<Item = &'a [T]>,
    mut out: impl Iterator<Item = &'b mut [i16; L]>,
    by: &[__m128i; 4],
    shift: __m128i,
) {
    let zero = _mm_setzero_si128();
    let mut last = zero;
    // The pairs for the next line and for the one after it, the newest last.
    let (mut these, mut others) = ([[zero; 2]; 3], [[zero; 2]; 3]);
    for line in lines.by_ref().take(N - 1) {
        let new = load(&T::register(line));
        let [_, a, b] = these;
        (these, others) = (others, [a, b, beside::<T, L>(last, new)]);
        last = new;
    }
    // Two lines at a time, so that no pair moves from one register to another in between.
    while let (Some(first), Some(line)) = (out.next(), lines.next()) {
        let new = load(&T::register(line));
        let pair = beside::<T, L>(last, new);
        settle::<T, L>(sums::<T, N, L>(&these, pair, by), shift, first);
        let [_, a, b] = these;
        these = [a, b, pair];
        let (Some(second), Some(line)) = (out.next(), lines.next()) else {
            return;
        };
        last = load(&T::register(line));
        let pair = beside::<T, L>(new, last);
        settle::<T, L>(sums::<T, N, L>(&others, pair, by), shift, second);
        let [_, a, b] = others;
        others = [a, b, pair];
    }
}

/// Whether `L` columns of `T` take the second half of a register.
#[inline(always)]
const fn whole_register<T: Line, const L: usize>() -> bool {
    L > if T::BYTES { 8 } else { 4 }
}

/// The lines `a` and `b` in turns; only as much of them as `L` columns take.
#[inline]
#[target_feature(enable = "sse4.1")]
fn beside<T: Line, const L: usize>(a: __m128i, b: __m128i) -> Pair {
    let (low, high) = if T::BYTES {
        (_mm_unpacklo_epi8(a, b), _mm_unpackhi_epi8(a, b))
    } else {
        (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b))
    };
    [low, if whole_register::<T, L>() { high } else { low }]
}

/// The sums of the lines in `before` and `newest` times the taps in `by`: of four taps, only the
/// last two pairs.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sums<T: Line, const N: usize, const L: usize>(
    before: &[Pair; 3],
    newest: Pair,
    by: &[__m128i; 4],
) -> Pair {
    let product = |v: __m128i, by: __m128i| {
        if T::BYTES {
            _mm_maddubs_epi16(v, by)
        } else {
            _mm_madd_epi16(v, by)
        }
    };
    let add = |a: __m128i, b: __m128i| {
        if T::BYTES {
            _mm_add_epi16(a, b)
        } else {
            _mm_add_epi32(a, b)
        }
    };
    let ([[a0, a1], [b0, b1], [c0, c1]], [d0, d1], [ab, cd, ef, gh]) = (*before, newest, *by);
    let sum = |a: __m128i, b: __m128i, c: __m128i, d: __m128i| {
        let sum = add(product(c, ef), product(d, gh));
        if N == 4 {
            return sum;
        }
        add(sum, add(product(a, ab), product(b, cd)))
    };
    let low = sum(a0, b0, c0, d0);
    if whole_register::<T, L>() {
        [low, sum(a1, b1, c1, d1)]
    } else {
        [low, low]
    }
}

/// Writes sums: of bytes as they are, of others shifted down by `shift`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn settle<T: Line, const L: usize>([low, high]: Pair, shift: __m128i, out: &mut [i16; L]) {
    if T::BYTES {
        return put(out, low, high);
    }
    // The low halves, not saturated: as the twin cuts them.
    let kept = _mm_set1_epi32(0xFFFF);
    let low = _mm_and_si128(_mm_sra_epi32(low, shift), kept);
    let v = if whole_register::<T, L>() {
        _mm_packus_epi32(low, _mm_and_si128(_mm_sra_epi32(high, shift), kept))
    } else {
        _mm_packus_epi32(low, low)
    };
    put(out, v, v);
}
