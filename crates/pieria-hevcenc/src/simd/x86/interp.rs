//! Interpolation of a whole block with SSE4.1: products of neighbours, or of lines laid side by
//! side, with two taps each are added in pairs. A block is taken in strips of eight columns
//! (the last one over some of the one before where the width isn't a multiple of eight), or
//! of four if it is no wider, each down every line before the next.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_blend_epi16, _mm_loadl_epi64, _mm_loadu_si128,
    _mm_madd_epi16, _mm_maddubs_epi16, _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32,
    _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_slli_epi32, _mm_srai_epi32,
    _mm_storel_epi64, _mm_storeu_si128, _mm_unpackhi_epi64, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

/// The first columns of the strips a block `width` across is taken in, `strip` columns each.
#[inline(always)]
fn strips(width: usize, strip: usize) -> impl Iterator<Item = usize> {
    (0..width)
        .step_by(strip)
        .map(move |x| x.min(width.saturating_sub(strip)))
}

/// Whether the outer four taps are zeros, as chroma's are.
fn short(taps: &[i32; 8]) -> bool {
    let [a, b, .., c, d] = taps;
    [a, b, c, d] == [&0; 4]
}

/// Each two taps side by side in every pair of bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn byte_pairs([a, b, c, d, e, f, g, h]: [i32; 8]) -> [__m128i; 4] {
    let pair = |a: i32, b: i32| _mm_set1_epi16((a & 0xFF | b << 8) as i16);
    [pair(a, b), pair(c, d), pair(e, f), pair(g, h)]
}

/// Each two taps side by side in every pair of 16-bit numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn word_pairs([a, b, c, d, e, f, g, h]: [i32; 8]) -> [__m128i; 4] {
    let pair = |a: i32, b: i32| _mm_set1_epi32(a & 0xFFFF | b << 16);
    [pair(a, b), pair(c, d), pair(e, f), pair(g, h)]
}

/// The eight bytes of an array, in the low half.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load8(from: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read.
    unsafe { _mm_loadl_epi64(from.as_ptr().cast()) }
}

/// The four numbers of an array, in the low half.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load4(from: &[i16; 4]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read.
    unsafe { _mm_loadl_epi64(from.as_ptr().cast()) }
}

/// Writes the numbers of `v` to `out`: eight, or the first four if it takes no more.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store(v: __m128i, out: &mut [i16]) {
    if let Some(out) = out.first_chunk_mut::<8>() {
        // SAFETY: the array takes the 16 bytes written.
        unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), v) };
    } else if let Some(out) = out.first_chunk_mut::<4>() {
        // SAFETY: the array takes the 8 bytes written.
        unsafe { _mm_storel_epi64(out.as_mut_ptr().cast(), v) };
    }
}

/// [`crate::inter::across_twin`] of bytes, for blocks 4 or at least 8 across. The products of
/// a sample's two and all eight added stay within 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn across(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    if short(taps) {
        across_by::<true>(lines, taps, width, out);
    } else {
        across_by::<false>(lines, taps, width, out);
    }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn across_by<const SHORT: bool>(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let [a, b, c, d] = byte_pairs(*taps);
    // For each of eight places, the two bytes a pair of taps takes.
    let first = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
    let second = _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10);
    let third = _mm_setr_epi8(4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12);
    let fourth = _mm_setr_epi8(6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14);
    for (line, out) in lines.iter().zip(out.chunks_exact_mut(width)) {
        if line.len() < width.max(8) + 8 {
            // The last strip's register would read past the line's end.
            crate::inter::across(line, taps, 0, out);
            continue;
        }
        for x in strips(width, 8) {
            let from = line.get(x..).and_then(<[u8]>::first_chunk::<16>);
            let (Some(from), Some(out)) = (from, out.get_mut(x..)) else {
                continue;
            };
            // SAFETY: the array holds the 16 bytes read.
            let v = unsafe { _mm_loadu_si128(from.as_ptr().cast()) };
            let product = |places, taps| _mm_maddubs_epi16(_mm_shuffle_epi8(v, places), taps);
            let mut sum = _mm_add_epi16(product(second, b), product(third, c));
            if !SHORT {
                let more = _mm_add_epi16(product(first, a), product(fourth, d));
                sum = _mm_add_epi16(sum, more);
            }
            store(sum, out);
        }
    }
}

/// The pairs of lines a filter takes but the newest: three laid side by side.
type Before = [__m128i; 3];

/// [`crate::inter::down_twin`] of bytes, for blocks 4 or at least 8 across.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn down(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let pairs = byte_pairs(*taps);
    let height = out.len() / width;
    if short(taps) {
        // The outer lines aren't read.
        let lines = lines.get(2..).unwrap_or_default();
        for x in strips(width, 8) {
            down_strip::<true>(lines, &pairs, x, (width, height), out);
        }
    } else {
        for x in strips(width, 8) {
            down_strip::<false>(lines, &pairs, x, (width, height), out);
        }
    }
}

/// The strip of [`down`] from column `x` on. Each line is laid beside the next once: the pairs
/// a filter takes for one line are, but for the newest, those it took two lines above.
#[inline]
#[target_feature(enable = "sse4.1")]
fn down_strip<const SHORT: bool>(
    lines: &[&[u8]],
    &[a, b, c, d]: &[__m128i; 4],
    x: usize,
    (width, height): (usize, usize),
    out: &mut [i16],
) {
    let load = |line: &[u8]| {
        let line = line.get(x..).unwrap_or_default();
        match line.first_chunk::<8>() {
            Some(from) => load8(from),
            None => load8(&std::array::from_fn(|i| line.get(i).copied().unwrap_or(0))),
        }
    };
    let sum = |[p, q, r]: Before, s| {
        if SHORT {
            return _mm_add_epi16(_mm_maddubs_epi16(r, b), _mm_maddubs_epi16(s, c));
        }
        _mm_add_epi16(
            _mm_add_epi16(_mm_maddubs_epi16(p, a), _mm_maddubs_epi16(q, b)),
            _mm_add_epi16(_mm_maddubs_epi16(r, c), _mm_maddubs_epi16(s, d)),
        )
    };
    let zero = _mm_setzero_si128();
    let (mut these, mut others, mut last) = ([zero; 3], [zero; 3], zero);
    let (first, rest) = lines.split_at(if SHORT { 3 } else { 7 }.min(lines.len()));
    for line in first {
        let new = load(line);
        let [_, q, r] = these;
        (these, others) = (others, [q, r, _mm_unpacklo_epi8(last, new)]);
        last = new;
    }
    // Two lines at a time, so that no pair moves from one register to another in between.
    let outs = out.chunks_exact_mut(2 * width).take(height / 2);
    for (out, two) in outs.zip(rest.as_chunks::<2>().0) {
        let (upper, lower) = out.split_at_mut(width);
        let new = load(two[0]);
        let pair = _mm_unpacklo_epi8(last, new);
        store(sum(these, pair), upper.get_mut(x..).unwrap_or_default());
        these = [these[1], these[2], pair];
        last = load(two[1]);
        let pair = _mm_unpacklo_epi8(new, last);
        store(sum(others, pair), lower.get_mut(x..).unwrap_or_default());
        others = [others[1], others[2], pair];
    }
}

/// [`crate::inter::down_twin`] of another filter's numbers, `from` in lines of `width`, for
/// blocks 4 or at least 8 across and an even count of lines.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn down_again(from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    for x in strips(width, 4) {
        let line = |k: usize| {
            let four = from.get(k * width + x..).and_then(<[i16]>::first_chunk);
            four.map_or(_mm_setzero_si128(), |four| load4(four))
        };
        // The 16 bits above the lowest six, as the twin cuts them.
        words_down::<10>(line, taps, x, width, out);
    }
}

/// [`crate::inter::down_twin`] of samples of 10 bits, likewise.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn down_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    for x in strips(width, 4) {
        let line = |k: usize| {
            let line = lines.get(k).and_then(|line| line.get(x..));
            let four = line.and_then(<[u16]>::first_chunk::<4>);
            // SAFETY: the array holds the 8 bytes read.
            four.map_or(_mm_setzero_si128(), |four| unsafe {
                _mm_loadl_epi64(four.as_ptr().cast())
            })
        };
        words_down::<14>(line, taps, x, width, out);
    }
}

/// Four columns of 16-bit numbers through a filter down, into `out` from column `x` on.
/// `line` gives those of each line from the first the filter reads. Of each sum the lowest
/// 16 - `LEFT` bits are cut off, and the 16 above them kept.
#[inline]
#[target_feature(enable = "sse4.1")]
fn words_down<const LEFT: i32>(
    line: impl Fn(usize) -> __m128i,
    taps: &[i32; 8],
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    let pairs = word_pairs(*taps);
    if short(taps) {
        words_strip::<true, LEFT>(line, &pairs, x, width, out);
    } else {
        words_strip::<false, LEFT>(line, &pairs, x, width, out);
    }
}

/// [`words_down`], as [`down_strip`] goes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn words_strip<const SHORT: bool, const LEFT: i32>(
    line: impl Fn(usize) -> __m128i,
    &[a, b, c, d]: &[__m128i; 4],
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    let sum = |[p, q, r]: Before, s| {
        let sum = if SHORT {
            _mm_add_epi32(_mm_madd_epi16(r, b), _mm_madd_epi16(s, c))
        } else {
            _mm_add_epi32(
                _mm_add_epi32(_mm_madd_epi16(p, a), _mm_madd_epi16(q, b)),
                _mm_add_epi32(_mm_madd_epi16(r, c), _mm_madd_epi16(s, d)),
            )
        };
        _mm_srai_epi32::<16>(_mm_slli_epi32::<LEFT>(sum))
    };
    let zero = _mm_setzero_si128();
    let (mut these, mut others, mut last) = ([zero; 3], [zero; 3], zero);
    // The outer lines of a short filter aren't read.
    let before = if SHORT { 2..5 } else { 0..7 };
    let mut next = before.end;
    for k in before {
        let new = line(k);
        let [_, q, r] = these;
        (these, others) = (others, [q, r, _mm_unpacklo_epi16(last, new)]);
        last = new;
    }
    for out in out.chunks_exact_mut(2 * width) {
        let (upper, lower) = out.split_at_mut(width);
        let new = line(next);
        let pair = _mm_unpacklo_epi16(last, new);
        let one = sum(these, pair);
        these = [these[1], these[2], pair];
        last = line(next + 1);
        let pair = _mm_unpacklo_epi16(new, last);
        let both = _mm_packs_epi32(one, sum(others, pair));
        others = [others[1], others[2], pair];
        next += 2;
        let four = |line: &mut [i16], v| {
            if let Some(out) = line.get_mut(x..).and_then(<[i16]>::first_chunk_mut::<4>) {
                // SAFETY: the array takes the 8 bytes written.
                unsafe { _mm_storel_epi64(out.as_mut_ptr().cast(), v) };
            }
        };
        four(upper, both);
        four(lower, _mm_unpackhi_epi64(both, both));
    }
}

/// [`crate::inter::across_twin`] of samples of 10 bits, for blocks 4 or at least 8 across.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn across_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    if short(taps) {
        across_words::<true>(lines, taps, width, out);
    } else {
        across_words::<false>(lines, taps, width, out);
    }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn across_words<const SHORT: bool>(
    lines: &[&[u16]],
    taps: &[i32; 8],
    width: usize,
    out: &mut [i16],
) {
    let [a, b, c, d] = word_pairs(*taps);
    for (line, out) in lines.iter().zip(out.chunks_exact_mut(width)) {
        if line.len() < width.max(8) + 7 {
            // The last strip's registers would read past the line's end.
            crate::inter::across(line, taps, 2, out);
            continue;
        }
        for x in strips(width, 8) {
            let from = line.get(x..).and_then(<[u16]>::first_chunk::<15>);
            let (Some(from), Some(out)) = (from, out.get_mut(x..)) else {
                continue;
            };
            let eight = |k: usize| {
                let eight = from.get(k..).and_then(<[u16]>::first_chunk::<8>);
                // SAFETY: the array holds the 16 bytes read.
                eight.map_or(_mm_setzero_si128(), |v| unsafe {
                    _mm_loadu_si128(v.as_ptr().cast())
                })
            };
            // The sums of every other place from `k` on: each pair of samples is two taps'.
            let sums = |k: usize| {
                let (q, r) = (
                    _mm_madd_epi16(eight(k + 2), b),
                    _mm_madd_epi16(eight(k + 4), c),
                );
                let sum = _mm_add_epi32(q, r);
                if SHORT {
                    return sum;
                }
                let (p, s) = (_mm_madd_epi16(eight(k), a), _mm_madd_epi16(eight(k + 6), d));
                _mm_add_epi32(sum, _mm_add_epi32(p, s))
            };
            let even = _mm_srai_epi32::<2>(sums(0));
            let odd = _mm_slli_epi32::<14>(sums(1));
            store(_mm_blend_epi16::<0b1010_1010>(even, odd), out);
        }
    }
}
