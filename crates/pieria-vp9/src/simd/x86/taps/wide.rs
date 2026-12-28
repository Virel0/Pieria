//! The interpolation filters' sums for samples above 8 bits with SSE4.1: two taps at a time,
//! the samples of both side by side and multiplied by the pair of taps, whose products are
//! added in 32 bits (`inter/taps.rs` has the arithmetic and its twin, `inter/walk.rs` the
//! way over a block).

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_loadu_si128, _mm_madd_epi16, _mm_min_epu16, _mm_packus_epi32,
    _mm_set1_epi16, _mm_set1_epi32, _mm_setr_epi8, _mm_shuffle_epi8, _mm_srai_epi32,
    _mm_storeu_si128, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::super::Sse41;
use crate::inter::taps::{Block, wide_row};
use crate::inter::walk::{Down, Places, Sums, walk};

/// The taps of a filter, two to each 32 bits, the first of them in the low half; and the
/// largest sample.
#[derive(Clone, Copy)]
struct Taps<'a> {
    pairs: [__m128i; 4],
    max: __m128i,
    /// The same as they came.
    taps: &'a [i16; 8],
    most: i32,
    /// Says the processor has SSE4.1, which every function here needs.
    _has: Sse41,
}

/// The sums of four places in 32 bits, rounded and shifted, from their samples in twos.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sums([t0, t2, t4, t6]: [__m128i; 4], [s0, s2, s4, s6]: [__m128i; 4]) -> __m128i {
    let early = _mm_add_epi32(_mm_madd_epi16(s0, t0), _mm_madd_epi16(s2, t2));
    let late = _mm_add_epi32(_mm_madd_epi16(s4, t4), _mm_madd_epi16(s6, t6));
    let sum = _mm_add_epi32(_mm_add_epi32(early, late), _mm_set1_epi32(64));
    _mm_srai_epi32::<7>(sum)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load(from: &[u16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn store(v: __m128i) -> [u16; 8] {
    let mut made = [0; 8];
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(made.as_mut_ptr().cast(), v) };
    made
}

/// The eight samples of `from` from `K` on; zeros past its end.
#[inline(always)]
fn part<const K: usize>(from: &[u16]) -> &[u16; 8] {
    let part = from.get(K..).and_then(|rest| rest.first_chunk());
    part.unwrap_or(&[0; 8])
}

/// Eight places across. The samples from `K` on lie in twos as the taps of every other place
/// want them: four loads for the even places, four for the odd ones.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across(taps: Taps<'_>, from: &[u16]) -> [u16; 8] {
    let even = [
        load(part::<0>(from)),
        load(part::<2>(from)),
        load(part::<4>(from)),
        load(part::<6>(from)),
    ];
    let odd = [
        load(part::<1>(from)),
        load(part::<3>(from)),
        load(part::<5>(from)),
        load(part::<7>(from)),
    ];
    let both = _mm_packus_epi32(sums(taps.pairs, even), sums(taps.pairs, odd));
    let turns = _mm_setr_epi8(0, 1, 8, 9, 2, 3, 10, 11, 4, 5, 12, 13, 6, 7, 14, 15);
    store(_mm_min_epu16(_mm_shuffle_epi8(both, turns), taps.max))
}

impl Places for Taps<'_> {
    type Sample = u16;

    fn plain_row(self, row: &[u16], step: usize, out: &mut [u16]) {
        wide_row(row, step, self.taps, self.most, out);
    }
}

impl Sums for Taps<'_> {
    #[inline(always)]
    fn sixteen(self, from: &[u16; 23]) -> [u16; 16] {
        let rest = from.get(8..).unwrap_or_default();
        // SAFETY: `self._has` says the processor has SSE4.1.
        let halves = unsafe { [across(self, from), across(self, rest)] };
        let mut made = [0; 16];
        let places = made.as_chunks_mut().0;
        places.iter_mut().zip(halves).for_each(|(to, s)| *to = s);
        made
    }

    #[inline(always)]
    fn eight(self, from: &[u16; 16]) -> [u16; 8] {
        // SAFETY: as in `sixteen`.
        unsafe { across(self, from) }
    }
}

impl Down<8> for Taps<'_> {
    type Row = __m128i;
    /// The first four columns, then the last four.
    type Two = [__m128i; 2];

    #[inline(always)]
    fn row(self, from: &[u16; 8]) -> __m128i {
        // SAFETY: `self._has` says the processor has SSE4.1.
        unsafe { load(from) }
    }

    #[inline(always)]
    fn two(self, above: __m128i, below: __m128i) -> [__m128i; 2] {
        // SAFETY: as in `row`.
        unsafe {
            [
                _mm_unpacklo_epi16(above, below),
                _mm_unpackhi_epi16(above, below),
            ]
        }
    }

    #[inline(always)]
    fn made(self, rows: [[__m128i; 2]; 4]) -> [u16; 8] {
        // SAFETY: as in `row`.
        unsafe {
            let low = sums(self.pairs, rows.map(|[low, _]| low));
            let high = sums(self.pairs, rows.map(|[_, high]| high));
            store(_mm_min_epu16(_mm_packus_epi32(low, high), self.max))
        }
    }
}

/// [`crate::simd::eight_tap_wide`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(crate) fn run(block: Block<'_, u16>, max: i32, has: Sse41) {
    let t = block.taps;
    let pair =
        |first: i16, second: i16| _mm_set1_epi32(i32::from(second) << 16 | i32::from(first as u16));
    let taps = Taps {
        pairs: [
            pair(t[0], t[1]),
            pair(t[2], t[3]),
            pair(t[4], t[5]),
            pair(t[6], t[7]),
        ],
        max: _mm_set1_epi16(max as i16),
        taps: t,
        most: max,
        _has: has,
    };
    walk(taps, block);
}
