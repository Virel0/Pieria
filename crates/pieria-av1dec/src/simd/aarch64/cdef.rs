//! The CDEF filter with NEON, eight samples at a time.

use std::arch::aarch64::{
    int16x8_t, uint16x8_t, vabdq_u16, vaddq_s16, vcgtq_u16, vcombine_u16, vcreate_u16, vdupq_n_s16,
    vdupq_n_u16, veorq_s16, vextq_u16, vmaxq_s16, vminq_s16, vminq_u16, vmlaq_n_s16, vqsubq_u16,
    vreinterpretq_s16_u16, vreinterpretq_u16_s16, vrshrq_n_s16, vshlq_u16, vsraq_n_s16, vsubq_s16,
};

use super::super::cdef::{Block, Rows, Taps, samples};
use super::{load, store};

/// Four samples as a number.
#[inline(always)]
fn four(from: &[u16; 4]) -> u64 {
    let [a, b, c, d] = from.map(u64::from);
    a | b << 16 | c << 32 | d << 48
}

/// The eight samples filtered together that start `step` from place `at`: a row of 8, or of
/// two rows of 4.
#[inline]
#[target_feature(enable = "neon")]
fn eight<const W: usize>(block: &Block<'_>, at: usize, step: isize) -> uint16x8_t {
    let at = at.wrapping_add_signed(step);
    if W == 8 {
        load(samples(block.lines, at))
    } else {
        let below = samples(block.lines, at.wrapping_add(block.stride));
        let above = vcreate_u16(four(samples(block.lines, at)));
        vcombine_u16(above, vcreate_u16(four(below)))
    }
}

/// `constrain( )` of the differences of `p` from `x`, `rise` being the shift negated.
#[inline]
#[target_feature(enable = "neon")]
fn constrained(p: uint16x8_t, x: uint16x8_t, strength: uint16x8_t, rise: int16x8_t) -> int16x8_t {
    let size = vabdq_u16(p, x);
    let kept = vminq_u16(vqsubq_u16(strength, vshlq_u16(size, rise)), size);
    let below = vreinterpretq_s16_u16(vcgtq_u16(x, p));
    vsubq_s16(veorq_s16(vreinterpretq_s16_u16(kept), below), below)
}

/// What a row's taps gave so far.
#[derive(Clone, Copy)]
struct Taken {
    x: uint16x8_t,
    sum: int16x8_t,
    max: int16x8_t,
    min: uint16x8_t,
}

impl Taken {
    /// Adds the taps `taps` for the samples at `at`, and the samples they take to the limits
    /// if `LIMITS`.
    #[inline]
    #[target_feature(enable = "neon")]
    fn add<const W: usize, const N: usize, const LIMITS: bool>(
        &mut self,
        block: &Block<'_>,
        at: usize,
        taps: &Taps<N>,
    ) {
        let strength = vdupq_n_u16(taps.strength);
        let rise = vdupq_n_s16(-((taps.shift & 15) as i16));
        for (places, &weight) in taps.places.iter().zip(&taps.weights) {
            let mut part = vdupq_n_s16(0);
            for &place in places {
                let p = eight::<W>(block, at, place);
                let q = eight::<W>(block, at, -place);
                part = vaddq_s16(part, constrained(p, self.x, strength, rise));
                part = vaddq_s16(part, constrained(q, self.x, strength, rise));
                if LIMITS {
                    let most = vmaxq_s16(vreinterpretq_s16_u16(p), vreinterpretq_s16_u16(q));
                    self.max = vmaxq_s16(self.max, most);
                    self.min = vminq_u16(self.min, vminq_u16(p, q));
                }
            }
            self.sum = vmlaq_n_s16(self.sum, part, weight);
        }
    }
}

/// [`super::super::cdef::filter`] with NEON.
#[target_feature(enable = "neon")]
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
            sum: vdupq_n_s16(0),
            max: vreinterpretq_s16_u16(x),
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
        let sum = vrshrq_n_s16::<4>(vsraq_n_s16::<15>(taken.sum, taken.sum));
        let mut filtered = vaddq_s16(vreinterpretq_s16_u16(x), sum);
        if PRI && SEC {
            let limited = vminq_s16(filtered, taken.max);
            filtered = vmaxq_s16(limited, vreinterpretq_s16_u16(taken.min));
        }
        let filtered = vreinterpretq_u16_s16(filtered);
        match out {
            [out] => store(out, filtered),
            [first, second] => {
                store(first, filtered);
                store(second, vextq_u16::<4>(filtered, filtered));
            }
            _ => {}
        }
    }
}
