//! Interpolation of samples of 10 bits, in the strips and by the filters of [`super`].

use std::arch::aarch64::{
    int16x8_t, vcombine_u16, vdup_n_u16, vdupq_n_s16, vdupq_n_u16, vhaddq_s16, vld1_u16, vld1q_u16,
    vmlaq_laneq_s16, vreinterpretq_s16_u16, vsraq_n_s16,
};

use super::super::transform::load;
use super::{HALF, MIRRORED, QUARTER, SHORT, kind, ordered, part, put, strips, windows};

/// A filter's taps, and what the sums of its two parts start at so that the samples count less
/// 512. The parts are the first four taps and the last four; but the third is with the last if
/// the fourth is the largest, so that the magnitudes of each part add up to 63 at most, and its
/// sum stays within 16 bits.
#[derive(Clone, Copy)]
struct Split {
    taps: int16x8_t,
    from: [int16x8_t; 2],
}

/// The split for `taps` in the order of [`kind`], which is given too.
#[inline]
#[target_feature(enable = "neon")]
fn split(taps: &[i32; 8]) -> (Split, u8) {
    let (kind, taps) = kind(taps);
    let [a, b, c, d, ..] = taps;
    let first = if kind == QUARTER || kind == MIRRORED {
        a + b + d
    } else {
        a + b + c + d
    };
    let from = [first, taps.iter().sum::<i32>() - first];
    let from = from.map(|sum| vdupq_n_s16((-512 * sum) as i16));
    let taps = load(&taps.map(|t| t as i16));
    (Split { taps, from }, kind)
}

/// The sums of eight registers of 10-bit samples times the taps, two bits cut off.
#[inline]
#[target_feature(enable = "neon")]
fn deep_sums<const KIND: u8>(v: &[int16x8_t; 8], split: Split) -> int16x8_t {
    let ([a, b, c, d, e, f, g, h], taps) = (ordered::<_, KIND>(v), split.taps);
    let [mut p, mut q] = split.from;
    p = vmlaq_laneq_s16::<3>(p, d, taps);
    q = vmlaq_laneq_s16::<5>(vmlaq_laneq_s16::<4>(q, e, taps), f, taps);
    if KIND == QUARTER || KIND == MIRRORED {
        q = vmlaq_laneq_s16::<2>(q, c, taps);
    } else {
        p = vmlaq_laneq_s16::<2>(p, c, taps);
    }
    if KIND != SHORT {
        p = vmlaq_laneq_s16::<1>(vmlaq_laneq_s16::<0>(p, a, taps), b, taps);
        q = vmlaq_laneq_s16::<6>(q, g, taps);
    }
    if KIND == HALF {
        q = vmlaq_laneq_s16::<7>(q, h, taps);
    }
    // Half their sum, which has no bits to lose above, and half of that. The taps add up to
    // 64, so that 512 less for each sample is this much less.
    vsraq_n_s16::<1>(vdupq_n_s16(64 * (512 / 4)), vhaddq_s16(p, q))
}

/// [`crate::inter::across_twin`] of samples of 10 bits, for blocks 4 or at least 8 across.
#[target_feature(enable = "neon")]
pub(in super::super) fn across(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let (split, kind) = split(taps);
    match kind {
        HALF => across_words::<HALF>(lines, split, width, out),
        QUARTER => across_words::<QUARTER>(lines, split, width, out),
        MIRRORED => across_words::<MIRRORED>(lines, split, width, out),
        _ => across_words::<SHORT>(lines, split, width, out),
    }
}

#[inline]
#[target_feature(enable = "neon")]
fn across_words<const KIND: u8>(lines: &[&[u16]], split: Split, width: usize, out: &mut [i16]) {
    strips(width, |x, columns| match columns {
        16 => {
            across_eight::<KIND, 8, 15>(lines, split, x, width, out);
            across_eight::<KIND, 8, 15>(lines, split, x + 8, width, out);
        }
        8 => across_eight::<KIND, 8, 15>(lines, split, x, width, out),
        _ => across_eight::<KIND, 4, 11>(lines, split, x, width, out),
    });
}

#[inline]
#[target_feature(enable = "neon")]
fn across_eight<const KIND: u8, const N: usize, const READ: usize>(
    lines: &[&[u16]],
    split: Split,
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    for (line, out) in lines.iter().zip(out.chunks_exact_mut(width)) {
        let from: Option<&[u16; READ]> = part(line, x);
        if let (Some(from), Some(out)) = (from, out.get_mut(x..).and_then(<[i16]>::first_chunk_mut))
        {
            let v = std::array::from_fn(|k| match part::<u16, N>(from, k) {
                Some(from) => words(from),
                None => vdupq_n_s16(0),
            });
            put::<N>([deep_sums::<KIND>(&v, split); 2], out);
        }
    }
}

/// [`crate::inter::down_twin`] of samples of 10 bits, for blocks 4 or at least 8 across.
#[target_feature(enable = "neon")]
pub(in super::super) fn down(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let (split, kind) = split(taps);
    match kind {
        HALF => down_words::<HALF>(lines, split, width, out),
        QUARTER => down_words::<QUARTER>(lines, split, width, out),
        MIRRORED => down_words::<MIRRORED>(lines, split, width, out),
        _ => down_words::<SHORT>(lines, split, width, out),
    }
}

#[inline]
#[target_feature(enable = "neon")]
fn down_words<const KIND: u8>(lines: &[&[u16]], split: Split, width: usize, out: &mut [i16]) {
    strips(width, |x, columns| match columns {
        16 => {
            down_eight::<KIND, 8>(lines, split, x, width, out);
            down_eight::<KIND, 8>(lines, split, x + 8, width, out);
        }
        8 => down_eight::<KIND, 8>(lines, split, x, width, out),
        _ => down_eight::<KIND, 4>(lines, split, x, width, out),
    });
}

#[inline]
#[target_feature(enable = "neon")]
fn down_eight<const KIND: u8, const N: usize>(
    lines: &[&[u16]],
    split: Split,
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    let zero = vdupq_n_s16(0);
    let lines = lines.iter().map(|line| match part::<u16, N>(line, x) {
        Some(from) => words(from),
        None => zero,
    });
    windows(lines, zero, width, out, |v, out| {
        if let Some(out) = out.get_mut(x..).and_then(<[i16]>::first_chunk_mut) {
            put::<N>([deep_sums::<KIND>(v, split); 2], out);
        }
    });
}

/// `N` samples of an array, 8 or 4, in the lowest places.
#[inline]
#[target_feature(enable = "neon")]
fn words<const N: usize>(from: &[u16; N]) -> int16x8_t {
    let eight = match (from.first_chunk::<8>(), from.first_chunk::<4>()) {
        // SAFETY: the array holds the 16 bytes read.
        (Some(from), _) => unsafe { vld1q_u16(from.as_ptr()) },
        // SAFETY: the array holds the 8 bytes read.
        (_, Some(from)) => vcombine_u16(unsafe { vld1_u16(from.as_ptr()) }, vdup_n_u16(0)),
        _ => vdupq_n_u16(0),
    };
    vreinterpretq_s16_u16(eight)
}
