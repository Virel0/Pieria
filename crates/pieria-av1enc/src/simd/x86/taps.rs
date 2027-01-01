//! The two passes of the eight-tap filter on samples of 16 bits, for taps with nothing at
//! either end, even, and of magnitudes adding up to 256 at most (`crate::simd::taps`): six
//! taps, taken two at a time by the multiplications that add neighbouring products.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_blend_epi16, _mm_loadu_si128, _mm_madd_epi16,
    _mm_maddubs_epi16, _mm_max_epi16, _mm_min_epi16, _mm_packs_epi32, _mm_packus_epi16,
    _mm_set1_epi16, _mm_set1_epi32, _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8,
    _mm_slli_epi32, _mm_srai_epi16, _mm_srai_epi32, _mm_storeu_si128, _mm_unpackhi_epi16,
    _mm_unpacklo_epi16,
};

use super::load_u16;
use crate::simd::taps::Source;

/// [`crate::simd::taps::along`] with SSE4.1, for a width of 4 or a multiple of 8.
pub(in crate::simd) fn along_sse41(
    source: Source<'_>,
    size: (usize, usize),
    taps: &[i16; 8],
    narrow: bool,
    out: &mut [i16],
) {
    checked!(along_inner(source, size, taps, narrow, out));
}

/// [`crate::simd::taps::down`] with SSE4.1, for a width of 4 or a multiple of 8.
pub(in crate::simd) fn down_sse41(
    input: &[i16],
    size: (usize, usize),
    taps: &[i16; 8],
    max: u16,
    out: &mut [u16],
) {
    if size.0.is_multiple_of(16) && super::wide() {
        return checked_wide!(wide::down_wide(input, size, taps, max, out));
    }
    checked!(down_inner(input, size, taps, max, out));
}

/// [`crate::simd::taps::part`] with SSE4.1, for a width of 4 or a multiple of 8.
pub(in crate::simd) fn part_sse41(
    input: &[i16],
    size: (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    if size.0.is_multiple_of(16) && super::wide() {
        return checked_wide!(wide::part(input, size, taps, out));
    }
    checked!(part_inner(input, size, taps, out));
}

/// Eight results of 16 bits into `out`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_i16(out: &mut [i16; 8], v: __m128i) {
    // SAFETY: the array holds the 8 values written.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), v) };
}

/// Eight samples of 16 bits into `out`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_u16(out: &mut [u16; 8], v: __m128i) {
    // SAFETY: the array holds the 8 values written.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), v) };
}

/// Eight results of the first pass as a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_i16(v: &[i16; 8]) -> __m128i {
    // SAFETY: the array holds the 8 values read.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// The six middle taps two by two, each pair in the halves of every 32-bit lane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pairs(taps: &[i16; 8]) -> [__m128i; 3] {
    let [_, a, b, c, d, e, f, _] = taps.map(i32::from);
    [(a, b), (c, d), (e, f)].map(|(even, odd)| _mm_set1_epi32((even & 0xffff) | (odd << 16)))
}

/// Eight outputs of the first pass from the 14 samples that count towards them, `s[1]` to
/// `s[14]` of the filter's window, given as `lo` (the first eight) and `hi` (the last eight,
/// the sixth on).
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight_along(lo: &[u16; 8], hi: &[u16; 8], taps: &Taps) -> __m128i {
    let (lo, hi) = (load_u16(lo), load_u16(hi));
    match taps {
        Taps::Halved([a, b, c]) => {
            // As bytes, the samples 1 to 8 and then 6 to 13 of the window: each output's
            // pair of neighbours for one pair of taps, side by side.
            let bytes = _mm_packus_epi16(lo, hi);
            let first = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 11);
            let second = _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 11, 11, 12, 12, 13);
            let third = _mm_setr_epi8(4, 5, 5, 6, 6, 7, 7, 11, 11, 12, 12, 13, 13, 14, 14, 15);
            let of =
                |at: __m128i, taps: &__m128i| _mm_maddubs_epi16(_mm_shuffle_epi8(bytes, at), *taps);
            let sum = _mm_add_epi16(_mm_add_epi16(of(first, a), of(second, b)), of(third, c));
            _mm_srai_epi16::<2>(_mm_add_epi16(sum, _mm_set1_epi16(2)))
        }
        Taps::Whole([a, b, c]) => {
            // The windows of the even outputs, then of the odd, for each pair of taps: the
            // samples from 1, 3 and 5 on, and from 2, 4 and 6 on.
            let from = |by: i32| shifted(lo, hi, by);
            let sums = |one: __m128i, two: __m128i, three: __m128i| {
                let sum = _mm_add_epi32(_mm_madd_epi16(one, *a), _mm_madd_epi16(two, *b));
                let sum = _mm_add_epi32(sum, _mm_madd_epi16(three, *c));
                _mm_srai_epi32::<3>(_mm_add_epi32(sum, _mm_set1_epi32(4)))
            };
            let even = sums(from(0), from(2), from(4));
            let odd = sums(from(1), from(3), from(5));
            _mm_blend_epi16::<0xaa>(even, _mm_slli_epi32::<16>(odd))
        }
    }
}

/// Eight samples of a window from `by` samples (0 to 5) into it: `lo` holds its first eight
/// and `hi` the eight from the sixth on.
#[inline]
#[target_feature(enable = "sse4.1")]
fn shifted(lo: __m128i, hi: __m128i, by: i32) -> __m128i {
    use std::arch::x86_64::{_mm_alignr_epi8, _mm_srli_si128};
    // The samples 8 on, which follow `lo`.
    let next = _mm_srli_si128::<6>(hi);
    match by {
        0 => lo,
        1 => _mm_alignr_epi8::<2>(next, lo),
        2 => _mm_alignr_epi8::<4>(next, lo),
        3 => _mm_alignr_epi8::<6>(next, lo),
        4 => _mm_alignr_epi8::<8>(next, lo),
        _ => hi,
    }
}

/// The taps as the first pass multiplies by them.
enum Taps {
    /// Halved, as bytes, for samples under 256: the products of a pair fit 16 bits.
    Halved([__m128i; 3]),
    /// Whole, for samples of any depth.
    Whole([__m128i; 3]),
}

/// [`crate::simd::taps::along`] eight outputs at a time.
#[target_feature(enable = "sse4.1")]
fn along_inner(
    (samples, stride): Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    narrow: bool,
    out: &mut [i16],
) {
    let taps = if narrow {
        let [_, a, b, c, d, e, f, _] = taps.map(|t| i32::from(t / 2));
        let pair = |even: i32, odd: i32| _mm_set1_epi16(((even & 0xff) | (odd << 8)) as i16);
        Taps::Halved([pair(a, b), pair(c, d), pair(e, f)])
    } else {
        Taps::Whole(pairs(taps))
    };
    for (line, row) in out.chunks_mut(w).zip(samples.chunks(stride)).take(rows) {
        let (parts, last) = line.as_chunks_mut::<8>();
        for (i, part) in parts.iter_mut().enumerate() {
            // The first and the last tap being nothing, the window's own ends aren't read.
            let window = row.get(8 * i + 1..).and_then(|r| r.first_chunk::<13>());
            let Some((lo, hi)) =
                window.and_then(|w| Some((w.first_chunk::<8>()?, w.last_chunk::<8>()?)))
            else {
                return;
            };
            store_i16(part, eight_along(lo, hi, &taps));
        }
        if let (Some(four), Some(window)) = (last.first_chunk_mut::<4>(), row.get(1..10)) {
            // A block 4 wide: its nine samples, then zeros for the outputs past it.
            let mut held = [0u16; 13];
            held.iter_mut().zip(window).for_each(|(d, &s)| *d = s);
            if let (Some(lo), Some(hi)) = (held.first_chunk::<8>(), held.last_chunk::<8>()) {
                let mut lanes = [0; 8];
                store_i16(&mut lanes, eight_along(lo, hi, &taps));
                let [a, b, c, d, ..] = lanes;
                *four = [a, b, c, d];
            }
        }
    }
}

/// Two rows' values interleaved: the first four of each, then the last four.
#[inline]
#[target_feature(enable = "sse4.1")]
fn interleaved(a: __m128i, b: __m128i) -> [__m128i; 2] {
    [_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b)]
}

/// The rows a second pass holds for eight columns: the pairs of rows 1 and 2, 2 and 3, and
/// so on to 5 and 6 of an output's eight, interleaved, and the last row read.
struct Held {
    pairs: [[__m128i; 2]; 5],
    before: __m128i,
}

/// Eight values of row `r` of `input`, `w` wide, from column `x` on; zeros where it has
/// none, and after the first four for a width of 4.
#[inline]
#[target_feature(enable = "sse4.1")]
fn column(input: &[i16], w: usize, (x, r): (usize, usize)) -> __m128i {
    let row = input.get(r * w + x..).unwrap_or(&[]);
    match (w, row.first_chunk::<8>(), row.first_chunk::<4>()) {
        (4, _, Some(&[a, b, c, d])) => load_i16(&[a, b, c, d, 0, 0, 0, 0]),
        (_, Some(eight), _) => load_i16(eight),
        _ => _mm_setzero_si128(),
    }
}

impl Held {
    /// The rows the first output of the columns from `x` on reads.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn new(input: &[i16], w: usize, x: usize) -> Self {
        let mut before = column(input, w, (x, 1));
        let mut pairs = [[_mm_setzero_si128(); 2]; 5];
        for (k, pair) in pairs.iter_mut().enumerate() {
            let row = column(input, w, (x, k + 2));
            *pair = interleaved(before, row);
            before = row;
        }
        Self { pairs, before }
    }

    /// The eight sums of output row `r`, rounded by `BITS` bits, in 16-bit lanes; then moves
    /// on a row. The rows an output reads are `r + 1` to `r + 6`: the pairs held have all
    /// of them but for the row it moves on to.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn next<const BITS: i32>(
        &mut self,
        input: &[i16],
        w: usize,
        (x, r): (usize, usize),
        taps: &[__m128i; 3],
    ) -> __m128i {
        let [a, b, c] = *taps;
        let half = _mm_set1_epi32(1 << (BITS - 1));
        let [one, next, two, after, three] = self.pairs;
        let sum = |i: usize| {
            let of = |pair: [__m128i; 2], taps| {
                _mm_madd_epi16(if i == 0 { pair[0] } else { pair[1] }, taps)
            };
            let sum = _mm_add_epi32(_mm_add_epi32(of(one, a), of(two, b)), of(three, c));
            _mm_srai_epi32::<BITS>(_mm_add_epi32(sum, half))
        };
        let both = _mm_packs_epi32(sum(0), sum(1));
        let row = column(input, w, (x, r + 7));
        self.pairs = [next, two, after, three, interleaved(self.before, row)];
        self.before = row;
        both
    }
}

/// [`crate::simd::taps::down`] eight columns at a time, from the top: two rows interleaved
/// serve three outputs, two rows apart, so each new row is read and interleaved once.
#[target_feature(enable = "sse4.1")]
fn down_inner(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], max: u16, out: &mut [u16]) {
    let taps = pairs(taps);
    let (zero, top) = (_mm_setzero_si128(), _mm_set1_epi16(max as i16));
    for x in (0..w).step_by(8) {
        let mut held = Held::new(input, w, x);
        for r in 0..h {
            let both = held.next::<11>(input, w, (x, r), &taps);
            let held_in = _mm_min_epi16(_mm_max_epi16(both, zero), top);
            let line = out.get_mut(r * w + x..).unwrap_or(&mut []);
            if w == 4 {
                let mut lanes = [0; 8];
                store_u16(&mut lanes, held_in);
                line.iter_mut().zip(lanes).take(4).for_each(|(d, s)| *d = s);
            } else if let Some(eight) = line.first_chunk_mut::<8>() {
                store_u16(eight, held_in);
            }
        }
    }
}

/// [`crate::simd::taps::part`] eight columns at a time.
#[target_feature(enable = "sse4.1")]
fn part_inner(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], out: &mut [i16]) {
    let taps = pairs(taps);
    for x in (0..w).step_by(8) {
        let mut held = Held::new(input, w, x);
        for r in 0..h {
            let both = held.next::<7>(input, w, (x, r), &taps);
            let line = out.get_mut(r * w + x..).unwrap_or(&mut []);
            if w == 4 {
                let mut lanes = [0; 8];
                store_i16(&mut lanes, both);
                line.iter_mut().zip(lanes).take(4).for_each(|(d, s)| *d = s);
            } else if let Some(eight) = line.first_chunk_mut::<8>() {
                store_i16(eight, both);
            }
        }
    }
}

mod bytes;
mod wide;
pub(in crate::simd) use bytes::{along_bytes_sse41, down_bytes_sse41};
