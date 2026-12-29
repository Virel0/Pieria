//! The interpolation filters' sums for samples of 8 bits with SSE4.1: two taps
//! at a time, the samples of both side by side and multiplied by the pair of
//! taps (`inter/taps.rs` has the arithmetic and its twin, `inter/walk.rs` the way over a
//! block). The products of a pair fit 16 bits with their sign, which a test checks of
//! every filter; the sums of pairs wrap as the arithmetic wants.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_loadu_si128,
    _mm_maddubs_epi16, _mm_packus_epi16, _mm_set1_epi16, _mm_setr_epi8, _mm_shuffle_epi8,
    _mm_srli_epi16, _mm_srli_si128, _mm_storeu_si128, _mm_subs_epu16, _mm_unpacklo_epi8,
};

use super::Sse41;
use crate::inter::taps::{Block, START, plain, plain_row};
use crate::inter::walk::{Down, Places, Sums, walk};

pub(crate) mod wide;

/// The taps of a filter, two to each 16 bits, the first of them in the low byte. The next
/// field says the processor has SSE4.1, which every function here needs, and the last holds the
/// taps as they came.
#[derive(Clone, Copy)]
struct Taps([__m128i; 4], Sse41, [i16; 8]);

/// The samples the sums stand for: `Round2`, less what the sums started above, held to a
/// byte. Two registers of eight sums give sixteen samples.
#[inline]
#[target_feature(enable = "sse4.1")]
fn finish(low: __m128i, high: __m128i) -> __m128i {
    let one = |sums| _mm_subs_epu16(_mm_srli_epi16::<7>(sums), _mm_set1_epi16(128));
    _mm_packus_epi16(one(low), one(high))
}

/// The products of the samples of all eight taps, two in each 16 bits of a register, added.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sums([t0, t2, t4, t6]: [__m128i; 4], [s0, s2, s4, s6]: [__m128i; 4]) -> __m128i {
    let early = _mm_add_epi16(_mm_maddubs_epi16(s0, t0), _mm_maddubs_epi16(s2, t2));
    let late = _mm_add_epi16(_mm_maddubs_epi16(s4, t4), _mm_maddubs_epi16(s6, t6));
    let start = _mm_set1_epi16(START as i16);
    _mm_add_epi16(_mm_add_epi16(early, late), start)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load(from: &[u8; 16]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The first eight bytes of `v`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn half(v: __m128i) -> [u8; 8] {
    _mm_cvtsi128_si64(v).to_ne_bytes()
}

/// The sixteen samples from `K` on lie in twos as the taps of every other place from `K` on
/// want them, so the places come in two registers, the even ones and the odd ones.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sixteen(Taps(taps, ..): Taps, from: &[u8; 23]) -> [u8; 16] {
    let even = sums(
        taps,
        [
            load(part::<0>(from)),
            load(part::<2>(from)),
            load(part::<4>(from)),
            load(part::<6>(from)),
        ],
    );
    let odd = sums(
        taps,
        [
            load(part::<1>(from)),
            load(part::<3>(from)),
            load(part::<5>(from)),
            load(part::<7>(from)),
        ],
    );
    let turns = _mm_setr_epi8(0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15);
    let both = _mm_shuffle_epi8(finish(even, odd), turns);
    let mut made = [0; 16];
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(made.as_mut_ptr().cast(), both) };
    made
}

/// The sixteen samples of `from` from `K` on.
#[inline(always)]
fn part<const K: usize>(from: &[u8; 23]) -> &[u8; 16] {
    const { assert!(K + 16 <= 23) };
    let part = from.get(K..).and_then(|rest| rest.first_chunk());
    part.unwrap_or(&[0; 16])
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn eight(Taps(taps, ..): Taps, from: &[u8; 16]) -> [u8; 8] {
    let all = load(from);
    let twos = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
    let (s0, s2) = (all, _mm_srli_si128::<2>(all));
    let (s4, s6) = (_mm_srli_si128::<4>(all), _mm_srli_si128::<6>(all));
    let sums = sums(
        taps,
        [
            _mm_shuffle_epi8(s0, twos),
            _mm_shuffle_epi8(s2, twos),
            _mm_shuffle_epi8(s4, twos),
            _mm_shuffle_epi8(s6, twos),
        ],
    );
    half(finish(sums, sums))
}

impl Places for Taps {
    type Sample = u8;

    fn plain_row(self, row: &[u8], step: usize, out: &mut [u8]) {
        plain_row(row, step, &self.2, out);
    }
}

impl Sums for Taps {
    #[inline(always)]
    fn sixteen(self, from: &[u8; 23]) -> [u8; 16] {
        // SAFETY: `self.1` says the processor has SSE4.1.
        unsafe { sixteen(self, from) }
    }

    #[inline(always)]
    fn eight(self, from: &[u8; 16]) -> [u8; 8] {
        // SAFETY: `self.1` says the processor has SSE4.1.
        unsafe { eight(self, from) }
    }
}

/// Eight columns at once, not sixteen: the rows at hand for them fill the registers.
impl Down<8> for Taps {
    type Row = __m128i;
    type Two = __m128i;

    #[inline(always)]
    fn row(self, from: &[u8; 8]) -> __m128i {
        // SAFETY: `self.1` says the processor has SSE4.1.
        unsafe { _mm_cvtsi64_si128(i64::from_ne_bytes(*from)) }
    }

    #[inline(always)]
    fn two(self, above: __m128i, below: __m128i) -> __m128i {
        // SAFETY: as in `row`.
        unsafe { _mm_unpacklo_epi8(above, below) }
    }

    #[inline(always)]
    fn made(self, rows: [__m128i; 4]) -> [u8; 8] {
        // SAFETY: as in `row`.
        unsafe {
            let sums = sums(self.0, rows);
            half(finish(sums, sums))
        }
    }
}

/// A pair of taps in each 16 bits, the first in the low byte.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(first: i16, second: i16) -> __m128i {
    _mm_set1_epi16(((second as u16) << 8 | (first as u16 & 0xFF)) as i16)
}

/// [`crate::simd::eight_tap`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(crate) fn run(block: Block<'_, u8>, has: Sse41) {
    let t = block.taps;
    // A whole sample's filter has a tap of 128, which is no byte with a sign.
    if t.iter().any(|tap| !(-128..128).contains(tap)) {
        return plain(block);
    }
    let pairs = [
        pair(t[0], t[1]),
        pair(t[2], t[3]),
        pair(t[4], t[5]),
        pair(t[6], t[7]),
    ];
    walk(Taps(pairs, has, *t), block);
}
