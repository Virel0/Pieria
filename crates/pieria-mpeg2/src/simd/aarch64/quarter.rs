//! MPEG-4 Part 2's quarter-sample predictions (`crate::quarter`) with NEON: each tap's samples
//! multiplied by its weight and added in 16 bits, eight half samples at a time.

use std::arch::aarch64::{
    uint8x8_t, uint8x16_t, uint16x8_t, vcombine_u8, vdup_n_u8, vdupq_n_u8, vdupq_n_u16,
    vget_high_u8, vget_low_u8, vhaddq_u8, vmlal_u8, vmlsl_u8, vmull_u8, vqrshrun_n_s16, vqtbl1_u8,
    vreinterpretq_s16_u16, vrhaddq_u8, vsubq_u16, vsubw_u8,
};

use super::predict::{load, low};
use crate::predict::{Target, View};
use crate::quarter::Quarter;
use crate::simd::rows::Rows;
use crate::simd::taps::{END, START, WHOLE, mirrored};

/// Eight half samples from their taps, `floor` being 1 in each lane where halves round down.
#[inline]
#[target_feature(enable = "neon")]
fn halves([a, b, c, d, e, f, g, h]: [uint8x8_t; 8], floor: uint16x8_t) -> uint8x8_t {
    let (three, six, twenty) = (vdup_n_u8(3), vdup_n_u8(6), vdup_n_u8(20));
    let sum = vmlal_u8(vmull_u8(d, twenty), e, twenty);
    let sum = vmlal_u8(vmlal_u8(sum, b, three), g, three);
    let sum = vmlsl_u8(vmlsl_u8(sum, c, six), f, six);
    // Below 0 the sums wrap round, and are read back as signed.
    let sum = vsubq_u16(vsubw_u8(vsubw_u8(sum, a), h), floor);
    vqrshrun_n_s16::<5>(vreinterpretq_s16_u16(sum))
}

/// The mean of `a` and `b`.
#[inline]
#[target_feature(enable = "neon")]
fn mean(a: uint8x16_t, b: uint8x16_t, floor: bool) -> uint8x16_t {
    if floor {
        vhaddq_u8(a, b)
    } else {
        vrhaddq_u8(a, b)
    }
}

/// The half samples after each of `here`'s, `next` being the samples one to the right.
#[inline]
#[target_feature(enable = "neon")]
fn across<const W: usize>(here: uint8x16_t, next: uint8x16_t, floor: uint16x8_t) -> uint8x16_t {
    let filtered = |line, taps: &[[u8; 8]; 8]| {
        halves(taps.map(|t| vqtbl1_u8(line, vget_low_u8(load(t)))), floor)
    };
    if W == 16 {
        vcombine_u8(filtered(here, &START), filtered(next, &END))
    } else {
        let line = vcombine_u8(vget_low_u8(here), vget_low_u8(next));
        let half = filtered(line, &WHOLE);
        vcombine_u8(half, half)
    }
}

/// The half samples below the fourth of eight lines.
#[inline]
#[target_feature(enable = "neon")]
fn down<const W: usize>(taps: &[uint8x16_t; 8], floor: uint16x8_t) -> uint8x16_t {
    let low = halves(taps.map(|t| vget_low_u8(t)), floor);
    let high = if W == 16 {
        halves(taps.map(|t| vget_high_u8(t)), floor)
    } else {
        low
    };
    vcombine_u8(low, high)
}

/// [`crate::quarter::predict`] for a block of 8 or 16 lines, or that itself where a line isn't in
/// its plane or there are more or fewer.
#[target_feature(enable = "neon")]
pub(super) fn predict<const W: usize>(
    src: &View<'_>,
    (x, y): (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    let n = t.height;
    let first = src.start + y * src.stride + x;
    let count = n + usize::from(by.down != 0);
    let from = |first| Rows::<W>::over(src.data, first, src.stride, count);
    let reads = (from(first), from(first + usize::from(by.right != 0)));
    let out = Rows::<W, &mut [u8]>::new(t.data, t.offset, t.stride, n);
    let ((Some(near), Some(next)), Some(mut out), 8 | 16) = (reads, out, n) else {
        crate::quarter::predict::<W>(src, (x, y), by, t);
        return;
    };
    let round = vdupq_n_u16(u16::from(by.floor));
    // The lines moved across, from the fourth place on, with those mirrored above and below.
    let mut lines = [vdupq_n_u8(0); 23];
    for (j, line) in lines.iter_mut().skip(3).take(count).enumerate() {
        let here = load(near.row(j));
        *line = if by.right == 0 {
            here
        } else {
            let next = load(next.row(j));
            let half = across::<W>(here, next, round);
            match by.right {
                1 => mean(half, here, by.floor),
                2 => half,
                _ => mean(half, next, by.floor),
            }
        };
    }
    let mut put = |j: usize, line: uint8x16_t| {
        let line = if by.average {
            vrhaddq_u8(load(out.row(j)), line)
        } else {
            line
        };
        out.put(j, low(line));
    };
    if by.down == 0 {
        for (j, &line) in lines.iter().skip(3).take(n).enumerate() {
            put(j, line);
        }
        return;
    }
    for (to, from) in mirrored(n) {
        let line = lines.get(from).copied();
        if let (Some(to), Some(line)) = (lines.get_mut(to), line) {
            *to = line;
        }
    }
    for (j, taps) in lines.array_windows::<8>().take(n).enumerate() {
        let half = down::<W>(taps, round);
        let [_, _, _, here, next, ..] = *taps;
        put(
            j,
            match by.down {
                1 => mean(half, here, by.floor),
                2 => half,
                _ => mean(half, next, by.floor),
            },
        );
    }
}
