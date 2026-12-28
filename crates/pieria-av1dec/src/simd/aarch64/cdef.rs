//! The CDEF filter with NEON, eight samples at a time, or sixteen bytes.

use std::arch::aarch64::{
    int8x16_t, int16x8_t, uint8x16_t, uint16x8_t, vabdq_u8, vabdq_u16, vaddq_s8, vaddq_s16,
    vcgtq_u16, vcltq_u8, vcombine_s8, vcombine_u8, vcombine_u16, vcreate_u8, vcreate_u16,
    vdupq_n_s8, vdupq_n_s16, vdupq_n_u8, vdupq_n_u16, veorq_s8, veorq_s16, vextq_u16, vget_low_s8,
    vld1q_u8, vmaxq_s16, vmaxq_u8, vminq_s16, vminq_u8, vminq_u16, vmlal_high_s8, vmlal_s8,
    vmlaq_n_s16, vqmovn_s16, vqsubq_u8, vqsubq_u16, vreinterpretq_s8_u8, vreinterpretq_s16_u16,
    vreinterpretq_u8_u16, vreinterpretq_u16_s16, vreinterpretq_u16_u8, vreinterpretq_u16_u32,
    vreinterpretq_u32_u16, vrshrq_n_s16, vsetq_lane_u16, vsetq_lane_u32, vshlq_u8, vshlq_u16,
    vsqaddq_u8, vsraq_n_s16, vst1q_u8, vsubq_s8, vsubq_s16,
};

use super::super::cdef::{Block, REACH, Rows, SIDE, Taps, Window, samples};
use super::{load, store};
use crate::util::at;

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

/// The samples of a window that lie one step from each of a block's.
type Moved = [u8; 7 * SIDE + 8];

/// The samples of `window` that lie `step` from those of its block, in rows [`SIDE`] apart.
#[inline(always)]
fn moved(window: &Window<u8>, step: isize) -> &Moved {
    let at = (REACH * SIDE + REACH).wrapping_add_signed(step);
    let from = window.as_flattened().get(at..);
    from.and_then(|from| from.first_chunk())
        .unwrap_or(const { &[0; 7 * SIDE + 8] })
}

/// Sixteen samples `i` times two rows of 8, or four of 4, into `from`.
#[inline]
#[target_feature(enable = "neon")]
fn sixteen<const W: usize>(from: &Moved, i: usize) -> uint8x16_t {
    /// `N` bytes of row `row`, as a number.
    #[inline(always)]
    fn some<const N: usize>(from: &Moved, row: usize) -> u64 {
        let row = from.get(row * SIDE..).and_then(|r| r.first_chunk::<N>());
        let mut all = [0; 8];
        all.iter_mut()
            .zip(row.into_iter().flatten())
            .for_each(|(to, &s)| *to = s);
        u64::from_le_bytes(all)
    }
    let [low, high] = if W == 8 {
        [0, 1].map(|k| some::<8>(from, 2 * i + k))
    } else {
        [0, 2].map(|k| some::<4>(from, 4 * i + k) | some::<4>(from, 4 * i + k + 1) << 32)
    };
    vcombine_u8(vcreate_u8(low), vcreate_u8(high))
}

/// A strength, and how far a difference is shifted before it is taken off it, as a count to
/// the left.
type Fading = (uint8x16_t, int8x16_t);

#[inline]
#[target_feature(enable = "neon")]
fn fading<const N: usize>(taps: &Taps<N>) -> Fading {
    (
        vdupq_n_u8(taps.strength as u8),
        vdupq_n_s8(-((taps.shift & 15) as i8)),
    )
}

/// `constrain( )` of the differences of the bytes `p` from `x`.
#[inline]
#[target_feature(enable = "neon")]
fn constrained_bytes(p: uint8x16_t, x: uint8x16_t, (strength, rise): Fading) -> int8x16_t {
    let size = vabdq_u8(p, x);
    let kept = vminq_u8(vqsubq_u8(strength, vshlq_u8(size, rise)), size);
    let below = vreinterpretq_s8_u8(vcltq_u8(p, x));
    vsubq_s8(veorq_s8(vreinterpretq_s8_u8(kept), below), below)
}

/// What the taps of sixteen bytes gave so far: the sums of the first eight and of the last,
/// and the limits.
#[derive(Clone, Copy)]
struct TakenBytes {
    x: uint8x16_t,
    sums: [int16x8_t; 2],
    max: uint8x16_t,
    min: uint8x16_t,
}

impl TakenBytes {
    /// Adds the taps `taps`, which take the samples `from`, for the samples `i` times
    /// sixteen into a block, and the samples they take to the limits if `LIMITS`.
    #[inline]
    #[target_feature(enable = "neon")]
    fn add<const W: usize, const N: usize, const LIMITS: bool>(
        &mut self,
        from: &[[[&Moved; 2]; N]; 2],
        i: usize,
        taps: &Taps<N>,
    ) {
        let by = fading(taps);
        for (places, &weight) in from.iter().zip(&taps.weights) {
            // Four differences of 15 at most.
            let mut part = vdupq_n_s8(0);
            for from in places.as_flattened() {
                let p = sixteen::<W>(from, i);
                part = vaddq_s8(part, constrained_bytes(p, self.x, by));
                if LIMITS {
                    self.max = vmaxq_u8(self.max, p);
                    self.min = vminq_u8(self.min, p);
                }
            }
            let weight = vdupq_n_s8(weight as i8);
            let [low, high] = &mut self.sums;
            *low = vmlal_s8(*low, vget_low_s8(part), vget_low_s8(weight));
            *high = vmlal_high_s8(*high, part, weight);
        }
    }
}

/// [`super::super::cdef::filter_bytes`] with NEON.
#[target_feature(enable = "neon")]
pub(in super::super) fn filter_bytes<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut [[u8; 8]; 8],
) {
    let block = moved(window, 0);
    let both = |place: isize| [moved(window, place), moved(window, -place)];
    let pri_from = pri.places.map(|places| places.map(both));
    let sec_from = sec.places.map(|places| places.map(both));
    let rows = 16 / W;
    for (i, out) in out.chunks_exact_mut(rows).enumerate().take(height / rows) {
        let x = sixteen::<W>(block, i);
        let mut taken = TakenBytes {
            x,
            sums: [vdupq_n_s16(0); 2],
            max: x,
            min: x,
        };
        if PRI && SEC {
            taken.add::<W, 1, true>(&pri_from, i, pri);
            taken.add::<W, 2, true>(&sec_from, i, sec);
        } else if PRI {
            taken.add::<W, 1, false>(&pri_from, i, pri);
        } else if SEC {
            taken.add::<W, 2, false>(&sec_from, i, sec);
        }
        let [low, high] = taken
            .sums
            .map(|sum| vqmovn_s16(vrshrq_n_s16::<4>(vsraq_n_s16::<15>(sum, sum))));
        // Held to a byte's range.
        let mut filtered = vsqaddq_u8(x, vcombine_s8(low, high));
        if PRI && SEC {
            filtered = vmaxq_u8(vminq_u8(filtered, taken.max), taken.min);
        }
        let mut bytes = [0; 16];
        // SAFETY: the array holds the 16 bytes written.
        unsafe { vst1q_u8(bytes.as_mut_ptr(), filtered) };
        for (out, row) in out.iter_mut().zip(bytes.as_chunks::<W>().0) {
            if let Some(out) = out.first_chunk_mut() {
                *out = *row;
            }
        }
    }
}

/// [`super::super::cdef::carry_bytes`] with NEON.
#[target_feature(enable = "neon")]
pub(in super::super) fn carry(own: &mut [[u8; SIDE]], w: usize, lines: &[u8], stride: usize) {
    for (i, to) in own.iter_mut().enumerate() {
        let row = lines.get(i * stride..).and_then(|row| row.first_chunk());
        let Some(row): Option<&[u8; SIDE]> = row else {
            return;
        };
        let left = u16::from_le_bytes([at(to, w), at(to, w + 1)]);
        // SAFETY: the array holds the 16 bytes read.
        let row = vreinterpretq_u16_u8(unsafe { vld1q_u8(row.as_ptr()) });
        let joined = vreinterpretq_u8_u16(vsetq_lane_u16::<0>(left, row));
        // SAFETY: the array holds the 16 bytes written.
        unsafe { vst1q_u8(to.as_mut_ptr(), joined) };
    }
}

/// [`super::super::cdef::carry_words`] with NEON.
#[target_feature(enable = "neon")]
pub(in super::super) fn carry_words(
    own: &mut [[u16; SIDE]],
    w: usize,
    lines: &[u16],
    stride: usize,
) {
    for (i, to) in own.iter_mut().enumerate() {
        let row = lines.get(i * stride..).and_then(|row| row.first_chunk());
        let Some(row): Option<&[u16; SIDE]> = row else {
            return;
        };
        let left = u32::from(at(to, w)) | u32::from(at(to, w + 1)) << 16;
        let (([first, last], _), ([to_first, to_last], _)) =
            (row.as_chunks::<8>(), to.as_chunks_mut::<8>())
        else {
            return;
        };
        let joined = vsetq_lane_u32::<0>(left, vreinterpretq_u32_u16(load(first)));
        store(to_first, vreinterpretq_u16_u32(joined));
        *to_last = *last;
    }
}
