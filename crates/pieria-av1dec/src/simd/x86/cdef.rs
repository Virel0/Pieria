//! The CDEF filter with SSE4.1, eight samples at a time.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_cvtsi32_si128, _mm_max_epi16, _mm_min_epi16,
    _mm_min_epu16, _mm_mullo_epi16, _mm_set_epi64x, _mm_set1_epi16, _mm_setzero_si128,
    _mm_sign_epi16, _mm_srai_epi16, _mm_srl_epi16, _mm_sub_epi16, _mm_subs_epu16,
    _mm_unpackhi_epi64,
};

use super::super::cdef::{Block, Rows, Taps, samples};
use super::{load, store};

/// Four samples as a number.
#[inline(always)]
fn four(from: &[u16; 4]) -> i64 {
    let [a, b, c, d] = from.map(u64::from);
    (a | b << 16 | c << 32 | d << 48) as i64
}

/// The eight samples filtered together that start `step` from place `at`: a row of 8, or of
/// two rows of 4.
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight<const W: usize>(block: &Block<'_>, at: usize, step: isize) -> __m128i {
    let at = at.wrapping_add_signed(step);
    if W == 8 {
        load(samples(block.lines, at))
    } else {
        let below = samples(block.lines, at.wrapping_add(block.stride));
        _mm_set_epi64x(four(below), four(samples(block.lines, at)))
    }
}

/// `constrain( )` of the differences of `p` from `x`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn constrained(p: __m128i, x: __m128i, strength: __m128i, shift: __m128i) -> __m128i {
    let diff = _mm_sub_epi16(p, x);
    let size = _mm_abs_epi16(diff);
    let left = _mm_subs_epu16(strength, _mm_srl_epi16(size, shift));
    _mm_sign_epi16(_mm_min_epi16(left, size), diff)
}

/// What a row's taps gave so far.
#[derive(Clone, Copy)]
struct Taken {
    x: __m128i,
    sum: __m128i,
    max: __m128i,
    min: __m128i,
}

impl Taken {
    /// Adds the taps `taps` for the samples at `at`, and the samples they take to the limits
    /// if `LIMITS`.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn add<const W: usize, const N: usize, const LIMITS: bool>(
        &mut self,
        block: &Block<'_>,
        at: usize,
        taps: &Taps<N>,
    ) {
        let strength = _mm_set1_epi16(taps.strength as i16);
        let shift = _mm_cvtsi32_si128((taps.shift & 15) as i32);
        for (places, &weight) in taps.places.iter().zip(&taps.weights) {
            let mut part = _mm_setzero_si128();
            for &place in places {
                let p = eight::<W>(block, at, place);
                let q = eight::<W>(block, at, -place);
                part = _mm_add_epi16(part, constrained(p, self.x, strength, shift));
                part = _mm_add_epi16(part, constrained(q, self.x, strength, shift));
                if LIMITS {
                    self.max = _mm_max_epi16(self.max, _mm_max_epi16(p, q));
                    self.min = _mm_min_epu16(self.min, _mm_min_epu16(p, q));
                }
            }
            let part = _mm_mullo_epi16(part, _mm_set1_epi16(weight));
            self.sum = _mm_add_epi16(self.sum, part);
        }
    }
}

/// [`super::super::cdef::filter`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn filter<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Rows,
) {
    let rows = 8 / W;
    for (i, out) in out.chunks_exact_mut(rows).enumerate() {
        if i * rows >= block.height {
            break;
        }
        let at = block.from + i * rows * block.stride;
        let x = eight::<W>(block, at, 0);
        let mut taken = Taken {
            x,
            sum: _mm_setzero_si128(),
            max: x,
            min: x,
        };
        if PRI && SEC {
            taken.add::<W, 1, true>(block, at, pri);
            taken.add::<W, 2, true>(block, at, sec);
        } else if PRI {
            taken.add::<W, 1, false>(block, at, pri);
        } else if SEC {
            taken.add::<W, 2, false>(block, at, sec);
        }
        let sum = _mm_add_epi16(taken.sum, _mm_srai_epi16::<15>(taken.sum));
        let sum = _mm_srai_epi16::<4>(_mm_add_epi16(sum, _mm_set1_epi16(8)));
        let mut filtered = _mm_add_epi16(x, sum);
        if PRI && SEC {
            filtered = _mm_max_epi16(_mm_min_epi16(filtered, taken.max), taken.min);
        }
        match out {
            [out] => store(out, filtered),
            [first, second] => {
                store(first, filtered);
                store(second, _mm_unpackhi_epi64(filtered, filtered));
            }
            _ => {}
        }
    }
}
