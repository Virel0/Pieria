//! The interpolation filters with SSE4.1 (its SSSE3 part), eight samples at a time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_add_epi32, _mm_blend_epi16, _mm_cvtsi32_si128,
    _mm_loadu_si128, _mm_madd_epi16, _mm_maddubs_epi16, _mm_packs_epi32, _mm_set1_epi8,
    _mm_set1_epi16, _mm_set1_epi32, _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8,
    _mm_sll_epi32, _mm_sra_epi16, _mm_sra_epi32, _mm_srl_epi32, _mm_sub_epi16, _mm_unpackhi_epi8,
    _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};
use std::array::from_fn;

use super::super::interp::{Last, Shape, Word};
use super::{first, load_words, store_some};

/// Sixteen bytes in a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_bytes(from: &[u8]) -> __m128i {
    let from: [u8; 16] = first(from);
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The first `N` numbers of `from`, in `some` with zeros after them where it ends before.
#[inline(always)]
fn window<'a, T: Copy + Default, const N: usize>(
    from: &'a [T],
    some: &'a mut [T; N],
) -> &'a [T; N] {
    if let Some(all) = from.first_chunk() {
        return all;
    }
    *some = first(from);
    some
}

/// The taps from `FIRST` on in pairs, divided by `1 << HALF`: tap `2 k` and the one after it.
#[inline(always)]
fn pairs<const FIRST: usize, const HALF: u32>(taps: &[i16; 8]) -> [[i16; 2]; 4] {
    from_fn(|k| from_fn(|i| crate::util::at(taps, FIRST + 2 * k + i) >> HALF))
}

/// The rows a filter down takes again, each with the row after it, by turns: those of the next
/// row's sum at the even places, and those of the one after that at the odd ones.
type Older = [[__m128i; 2]; 6];

/// [`super::super::interp::Source::filter`] from samples of 8 bits.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn bytes<const FIRST: usize, const N: usize>(
    data: &[u8],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let taps = pairs::<FIRST, 1>(taps)
        .map(|[a, b]| _mm_set1_epi16(i16::from_le_bytes([a as u8, b as u8])));
    let start = data.get(FIRST * shape.step..).unwrap_or_default();
    if shape.step == 1 {
        bytes_across::<N>(start, shape, &taps, last, out);
    } else {
        bytes_down::<N>(start, shape, &taps, last, out);
    }
}

/// The last rounding of sums of halved taps.
#[derive(Clone, Copy)]
struct Rounded {
    round: __m128i,
    shift: __m128i,
    bias: __m128i,
}

impl Rounded {
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn new(last: Last) -> Self {
        let shift = last.shift - 1;
        Self {
            round: _mm_set1_epi16((1 << shift) >> 1),
            shift: _mm_cvtsi32_si128(shift as i32),
            bias: _mm_set1_epi16(last.bias as i16),
        }
    }

    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn end(self, sum: __m128i) -> __m128i {
        _mm_sub_epi16(_mm_sra_epi16(sum, self.shift), self.bias)
    }
}

/// [`bytes`] along rows. A product of a register's bytes with a pair of taps has a sum for
/// every other place, so the places between them take registers of their own.
#[inline]
#[target_feature(enable = "sse4.1")]
fn bytes_across<const N: usize>(
    start: &[u8],
    shape: Shape,
    taps: &[__m128i; 4],
    last: Last,
    out: &mut [i16],
) {
    if shape.w <= 8 {
        return few_bytes_across::<N>(start, shape, taps, last, out);
    }
    let last = Rounded::new(last);
    for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
        let row = start.get(y * shape.stride..).unwrap_or_default();
        for (x, out) in out.chunks_mut(16).enumerate() {
            let mut some = [0; 32];
            let near = window(row.get(x * 16..).unwrap_or_default(), &mut some);
            let from = |k: usize| load_bytes(near.get(k..k + 16).unwrap_or_default());
            let [mut even, mut odd] = [last.round; 2];
            for (k, tap) in taps.iter().enumerate().take(N / 2) {
                even = _mm_add_epi16(even, _mm_maddubs_epi16(from(2 * k), *tap));
                odd = _mm_add_epi16(odd, _mm_maddubs_epi16(from(2 * k + 1), *tap));
            }
            let (even, odd) = (last.end(even), last.end(odd));
            let (low, high) = out.split_at_mut(out.len().min(8));
            store_some(low, _mm_unpacklo_epi16(even, odd));
            if !high.is_empty() {
                store_some(high, _mm_unpackhi_epi16(even, odd));
            }
        }
    }
}

/// [`bytes_across`] for rows of eight at most, whose sums fit one register: each sample goes
/// next to the one after it, for the first pair of taps, and further on for the others.
#[inline]
#[target_feature(enable = "sse4.1")]
fn few_bytes_across<const N: usize>(
    start: &[u8],
    shape: Shape,
    taps: &[__m128i; 4],
    last: Last,
    out: &mut [i16],
) {
    let last = Rounded::new(last);
    let first = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
    let places: [__m128i; 4] = [0, 2, 4, 6].map(|by| _mm_add_epi8(first, _mm_set1_epi8(by)));
    for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
        let mut some = [0; 16];
        let row = start.get(y * shape.stride..).unwrap_or_default();
        let near = load_bytes(window::<_, 16>(row, &mut some));
        let mut sum = last.round;
        for (tap, places) in taps.iter().zip(places).take(N / 2) {
            sum = _mm_add_epi16(sum, _mm_maddubs_epi16(_mm_shuffle_epi8(near, places), *tap));
        }
        store_some(out, last.end(sum));
    }
}

/// [`bytes`] down columns, sixteen of them at a time from the first row to the last: a row
/// goes into the sums of several, and is read once.
#[inline]
#[target_feature(enable = "sse4.1")]
fn bytes_down<const N: usize>(
    start: &[u8],
    shape: Shape,
    taps: &[__m128i; 4],
    last: Last,
    out: &mut [i16],
) {
    let last = Rounded::new(last);
    for x in (0..shape.w).step_by(16) {
        let row = |y: usize| load_bytes(start.get(y * shape.stride + x..).unwrap_or_default());
        let both = |a, b| [_mm_unpacklo_epi8(a, b), _mm_unpackhi_epi8(a, b)];
        let mut older: Older = [[_mm_setzero_si128(); 2]; 6];
        let mut before = row(0);
        for (k, slot) in older.iter_mut().enumerate().take(N - 2) {
            let after = row(k + 1);
            *slot = both(before, after);
            before = after;
        }
        let mut rows = out.chunks_exact_mut(shape.w).enumerate();
        while rows.len() > 0 {
            for odd in 0..2 {
                let Some((y, out)) = rows.next() else {
                    break;
                };
                let after = row(y + N - 1);
                let mut pair = both(before, after);
                before = after;
                let [mut low, mut high] = [last.round; 2];
                // From the last two rows to the first, each pair to where the one before it was.
                for (k, tap) in taps.iter().enumerate().take(N / 2).rev() {
                    let [a, b] = pair;
                    low = _mm_add_epi16(low, _mm_maddubs_epi16(a, *tap));
                    high = _mm_add_epi16(high, _mm_maddubs_epi16(b, *tap));
                    if let Some(slot) = k.checked_sub(1).and_then(|k| older.get_mut(2 * k + odd)) {
                        pair = std::mem::replace(slot, pair);
                    }
                }
                let out = out.get_mut(x..).unwrap_or_default();
                let (first, second) = out.split_at_mut(out.len().min(8));
                store_some(first, last.end(low));
                if !second.is_empty() {
                    store_some(second, last.end(high));
                }
            }
        }
    }
}

/// [`super::super::interp::words`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn words<T: Word, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let taps = pairs::<FIRST, 0>(taps)
        .map(|[a, b]| _mm_set1_epi32(i32::from(a as u16) | i32::from(b) << 16));
    let start = data.get(FIRST * shape.step..).unwrap_or_default();
    if shape.step == 1 {
        words_across::<T, N>(start, shape, &taps, last, out);
    } else if shape.w > 4 {
        words_down::<T, N, true>(start, shape, &taps, last, out);
    } else {
        words_down::<T, N, false>(start, shape, &taps, last, out);
    }
}

/// [`words`] along rows, as [`bytes_across`].
#[inline]
#[target_feature(enable = "sse4.1")]
fn words_across<T: Word, const N: usize>(
    start: &[T],
    shape: Shape,
    taps: &[__m128i; 4],
    last: Last,
    out: &mut [i16],
) {
    let round = _mm_set1_epi32(((1 << last.shift) >> 1) - (last.bias << last.shift));
    let shift = _mm_cvtsi32_si128(last.shift as i32);
    // The odd places' sums end in the upper half of their lanes.
    let up = _mm_cvtsi32_si128(16 - last.shift as i32);
    for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
        let row = start.get(y * shape.stride..).unwrap_or_default();
        for (x, out) in out.chunks_mut(8).enumerate() {
            let mut some = [T::default(); 16];
            let near = window(row.get(x * 8..).unwrap_or_default(), &mut some);
            let from = |k: usize| load_words(near.get(k..k + 8).unwrap_or_default());
            let [mut even, mut odd] = [round; 2];
            for (k, tap) in taps.iter().enumerate().take(N / 2) {
                even = _mm_add_epi32(even, _mm_madd_epi16(from(2 * k), *tap));
                odd = _mm_add_epi32(odd, _mm_madd_epi16(from(2 * k + 1), *tap));
            }
            let (even, odd) = (_mm_srl_epi32(even, shift), _mm_sll_epi32(odd, up));
            store_some(out, _mm_blend_epi16::<0b1010_1010>(even, odd));
        }
    }
}

/// [`words`] down columns, eight of them at a time, as [`bytes_down`]; four at most unless
/// `WIDE`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn words_down<T: Word, const N: usize, const WIDE: bool>(
    start: &[T],
    shape: Shape,
    taps: &[__m128i; 4],
    last: Last,
    out: &mut [i16],
) {
    let round = _mm_set1_epi32(((1 << last.shift) >> 1) - (last.bias << last.shift));
    let shift = _mm_cvtsi32_si128(last.shift as i32);
    for x in (0..shape.w).step_by(8) {
        let row = |y: usize| load_words(start.get(y * shape.stride + x..).unwrap_or_default());
        let both = |a, b| {
            let low = _mm_unpacklo_epi16(a, b);
            [low, if WIDE { _mm_unpackhi_epi16(a, b) } else { low }]
        };
        let mut older: Older = [[_mm_setzero_si128(); 2]; 6];
        let mut before = row(0);
        for (k, slot) in older.iter_mut().enumerate().take(N - 2) {
            let after = row(k + 1);
            *slot = both(before, after);
            before = after;
        }
        let mut rows = out.chunks_exact_mut(shape.w).enumerate();
        while rows.len() > 0 {
            for odd in 0..2 {
                let Some((y, out)) = rows.next() else {
                    break;
                };
                let after = row(y + N - 1);
                let mut pair = both(before, after);
                before = after;
                let [mut low, mut high] = [round; 2];
                // From the last two rows to the first, each pair to where the one before it was.
                for (k, tap) in taps.iter().enumerate().take(N / 2).rev() {
                    let [a, b] = pair;
                    low = _mm_add_epi32(low, _mm_madd_epi16(a, *tap));
                    if WIDE {
                        high = _mm_add_epi32(high, _mm_madd_epi16(b, *tap));
                    }
                    if let Some(slot) = k.checked_sub(1).and_then(|k| older.get_mut(2 * k + odd)) {
                        pair = std::mem::replace(slot, pair);
                    }
                }
                let low = _mm_sra_epi32(low, shift);
                let high = if WIDE {
                    _mm_sra_epi32(high, shift)
                } else {
                    low
                };
                let out = out.get_mut(x..).unwrap_or_default();
                store_some(out, _mm_packs_epi32(low, high));
            }
        }
    }
}
