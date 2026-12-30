//! Interpolation of a whole block with NEON, in strips of sixteen columns, of eight, or of four
//! for a block no wider, each down every line before the next. The last strip lies over some of
//! the one before where the width isn't a multiple of eight. The filters are the
//! specification's.

use std::arch::aarch64::{
    int16x8_t, uint8x16_t, uint16x8_t, vaddl_high_u8, vaddl_u8, vaddq_u16, vcombine_s16,
    vcombine_u8, vcombine_u16, vcreate_u8, vdup_n_s16, vdup_n_u8, vdup_n_u16, vdupq_n_s16,
    vdupq_n_u8, vdupq_n_u16, vget_low_s16, vget_low_u8, vhaddq_s16, vld1_s16, vld1_u8, vld1_u16,
    vld1q_u8, vld1q_u16, vmlal_high_laneq_s16, vmlal_high_u8, vmlal_laneq_s16, vmlal_u8,
    vmlaq_laneq_s16, vmlaq_n_u16, vmlsl_high_u8, vmlsl_u8, vmlsq_n_u16, vmull_high_laneq_s16,
    vmull_high_u8, vmull_laneq_s16, vmull_u8, vmulq_n_u16, vreinterpretq_s16_u16, vshrn_high_n_s32,
    vshrn_n_s32, vsraq_n_s16, vst1_s16, vsubl_high_u8, vsubl_u8, vsubq_u16,
};

use super::transform::{load, store};

/// Calls `strip` for the strips a block `width` across, 4 or at least 8, is taken in: with
/// each one's first column and how many it has, 16, 8 or 4.
#[inline(always)]
fn strips(width: usize, mut strip: impl FnMut(usize, usize)) {
    if width < 8 {
        return strip(0, 4);
    }
    let mut x = 0;
    while x + 16 <= width {
        strip(x, 16);
        x += 16;
    }
    while x < width {
        strip(x.min(width - 8), 8);
        x += 8;
    }
}

/// The filter between two samples, whose taps are the same from both ends.
const HALF: u8 = 0;
/// The filter a quarter of the way, whose outer taps are -1, and 1 and 0.
const QUARTER: u8 = 1;
/// The filter three quarters of the way, which is the one of a quarter from the other end.
const MIRRORED: u8 = 2;
/// Chroma's filters, whose outer four taps are zeros.
const SHORT: u8 = 3;

/// Which of the specification's filters `taps` are of, and the taps, from the other end if
/// [`MIRRORED`].
fn kind(taps: &[i32; 8]) -> (u8, [i32; 8]) {
    let [a, b, c, d, e, f, g, h] = *taps;
    match taps {
        [0, 0, .., 0, 0] => (SHORT, *taps),
        [0, ..] => (MIRRORED, [h, g, f, e, d, c, b, a]),
        [.., 0] => (QUARTER, *taps),
        _ => (HALF, *taps),
    }
}

/// Eight registers in the order the taps of [`kind`] are in.
#[inline(always)]
fn ordered<V: Copy, const KIND: u8>(v: &[V; 8]) -> [V; 8] {
    let [a, b, c, d, e, f, g, h] = *v;
    if KIND == MIRRORED {
        [h, g, f, e, d, c, b, a]
    } else {
        *v
    }
}

/// The first `N` of `line` from place `x` on.
#[inline(always)]
fn part<V, const N: usize>(line: &[V], x: usize) -> Option<&[V; N]> {
    line.get(x..).and_then(<[V]>::first_chunk)
}

/// Writes as many numbers as `out` takes.
#[inline]
#[target_feature(enable = "neon")]
fn put<const N: usize>(v: [int16x8_t; 2], out: &mut [i16; N]) {
    let (eights, rest) = out.as_chunks_mut::<8>();
    for (out, v) in eights.iter_mut().zip(v) {
        store(v, out);
    }
    if let Some(out) = rest.first_chunk_mut::<4>() {
        // SAFETY: the array takes the 8 bytes written.
        unsafe { vst1_s16(out.as_mut_ptr(), vget_low_s16(v[0])) };
    }
}

/// `N` bytes of an array, 16, 8 or 4, in the lowest places.
#[inline]
#[target_feature(enable = "neon")]
fn bytes<const N: usize>(from: &[u8; N]) -> uint8x16_t {
    if let Some(from) = from.first_chunk::<16>() {
        // SAFETY: the array holds the 16 bytes read.
        return unsafe { vld1q_u8(from.as_ptr()) };
    }
    let eight = match (from.first_chunk::<8>(), from.first_chunk::<4>()) {
        // SAFETY: the array holds the 8 bytes read.
        (Some(from), _) => unsafe { vld1_u8(from.as_ptr()) },
        (_, Some(from)) => vcreate_u8(u32::from_le_bytes(*from).into()),
        _ => vdup_n_u8(0),
    };
    vcombine_u8(eight, vdup_n_u8(0))
}

/// `N` numbers of an array, 8 or 4, likewise.
#[inline]
#[target_feature(enable = "neon")]
fn numbers<const N: usize>(from: &[i16; N]) -> int16x8_t {
    match (from.first_chunk::<8>(), from.first_chunk::<4>()) {
        (Some(from), _) => load(from),
        // SAFETY: the array holds the 8 bytes read.
        (_, Some(from)) => vcombine_s16(unsafe { vld1_s16(from.as_ptr()) }, vdup_n_s16(0)),
        _ => vdupq_n_s16(0),
    }
}

/// Samples of two bytes, likewise.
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

/// Calls `each` for each line of `out`, `width` numbers, with eight of `lines` that follow each
/// other, from its own on.
#[inline(always)]
fn windows<V: Copy>(
    mut lines: impl Iterator<Item = V>,
    zero: V,
    width: usize,
    out: &mut [i16],
    mut each: impl FnMut(&[V; 8], &mut [i16]),
) {
    let mut v = [zero; 8];
    for (to, line) in v.iter_mut().skip(1).zip(&mut lines) {
        *to = line;
    }
    for (line, out) in lines.zip(out.chunks_exact_mut(width)) {
        let [_, b, c, d, e, f, g, h] = v;
        v = [b, c, d, e, f, g, h, line];
        each(&v, out);
    }
}

/// The sums of eight registers of bytes times the taps, whose magnitudes are `by`, of all their
/// columns or, unless `WIDE`, the first eight. Every filter's taps are zeros or less at the
/// third and the sixth place, and zeros or more at the second, the fourth and the fifth. The
/// sums stay within 16 bits.
#[inline]
#[target_feature(enable = "neon")]
fn sums<const KIND: u8, const WIDE: bool>(
    v: &[uint8x16_t; 8],
    by: &[uint8x16_t; 8],
) -> [int16x8_t; 2] {
    let [a, b, c, d, e, f, g, h] = ordered::<_, KIND>(v);
    if KIND == HALF {
        // Two samples at a time that count the same.
        let pairs = [(d, e), (c, f), (b, g), (a, h)];
        let low = halves(pairs.map(|(a, b)| vaddl_u8(vget_low_u8(a), vget_low_u8(b))));
        let high = if WIDE {
            halves(pairs.map(|(a, b)| vaddl_high_u8(a, b)))
        } else {
            low
        };
        return [low, high];
    }
    let [_, tb, tc, td, te, tf, ..] = *by;
    let mut low = vmull_u8(vget_low_u8(d), vget_low_u8(td));
    let mut high = if WIDE { vmull_high_u8(d, td) } else { low };
    macro_rules! more {
        ($($low:ident $high:ident $v:ident $by:ident,)*) => {$(
            low = $low(low, vget_low_u8($v), vget_low_u8($by));
            if WIDE {
                high = $high(high, $v, $by);
            }
        )*};
    }
    more!(vmlal_u8 vmlal_high_u8 e te, vmlsl_u8 vmlsl_high_u8 c tc, vmlsl_u8 vmlsl_high_u8 f tf,);
    if KIND != SHORT {
        more!(vmlal_u8 vmlal_high_u8 b tb,);
        low = vaddq_u16(low, vsubl_u8(vget_low_u8(g), vget_low_u8(a)));
        if WIDE {
            high = vaddq_u16(high, vsubl_high_u8(g, a));
        }
    }
    [low, high].map(|v| vreinterpretq_s16_u16(v))
}

/// The sums of [`HALF`]'s taps times the sums of the samples that take them: the middle two,
/// and outwards.
#[inline]
#[target_feature(enable = "neon")]
fn halves([middle, second, third, outer]: [uint16x8_t; 4]) -> int16x8_t {
    let sum = vmulq_n_u16(middle, 40);
    let sum = vmlsq_n_u16(sum, second, 11);
    vreinterpretq_s16_u16(vsubq_u16(vmlaq_n_u16(sum, third, 4), outer))
}

/// [`crate::inter::across_twin`] of bytes, for blocks 4 or at least 8 across.
#[target_feature(enable = "neon")]
pub(super) fn across(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let (kind, taps) = kind(taps);
    let by = taps.map(|t| vdupq_n_u8(t.unsigned_abs() as u8));
    strips(width, |x, columns| match (kind, columns) {
        (HALF, 16) => across_strip::<HALF, 16, 23>(lines, &by, x, width, out),
        (HALF, 8) => across_strip::<HALF, 8, 15>(lines, &by, x, width, out),
        (HALF, _) => across_strip::<HALF, 4, 11>(lines, &by, x, width, out),
        (QUARTER, 16) => across_strip::<QUARTER, 16, 23>(lines, &by, x, width, out),
        (QUARTER, 8) => across_strip::<QUARTER, 8, 15>(lines, &by, x, width, out),
        (QUARTER, _) => across_strip::<QUARTER, 4, 11>(lines, &by, x, width, out),
        (MIRRORED, 16) => across_strip::<MIRRORED, 16, 23>(lines, &by, x, width, out),
        (MIRRORED, 8) => across_strip::<MIRRORED, 8, 15>(lines, &by, x, width, out),
        (MIRRORED, _) => across_strip::<MIRRORED, 4, 11>(lines, &by, x, width, out),
        (_, 16) => across_strip::<SHORT, 16, 23>(lines, &by, x, width, out),
        (_, 8) => across_strip::<SHORT, 8, 15>(lines, &by, x, width, out),
        (_, _) => across_strip::<SHORT, 4, 11>(lines, &by, x, width, out),
    });
}

/// The strip of [`across`] of `N` columns from column `x` on, for which `READ` bytes of a line
/// are read. Not inlined, as with the taps known to be each the same all along the compiler
/// takes the registers' halves apart.
#[inline(never)]
#[target_feature(enable = "neon")]
fn across_strip<const KIND: u8, const N: usize, const READ: usize>(
    lines: &[&[u8]],
    by: &[uint8x16_t; 8],
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    let by = *by;
    for (line, out) in lines.iter().zip(out.chunks_exact_mut(width)) {
        let from: Option<&[u8; READ]> = part(line, x);
        if let (Some(from), Some(out)) = (from, out.get_mut(x..).and_then(<[i16]>::first_chunk_mut))
        {
            let v = std::array::from_fn(|k| match part::<u8, N>(from, k) {
                Some(from) => bytes(from),
                None => vdupq_n_u8(0),
            });
            let sums = if N == 16 {
                sums::<KIND, true>(&v, &by)
            } else {
                sums::<KIND, false>(&v, &by)
            };
            put::<N>(sums, out);
        }
    }
}

/// [`crate::inter::down_twin`] of bytes, for blocks 4 or at least 8 across.
#[target_feature(enable = "neon")]
pub(super) fn down(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let (kind, taps) = kind(taps);
    let by = taps.map(|t| vdupq_n_u8(t.unsigned_abs() as u8));
    strips(width, |x, columns| match (kind, columns) {
        (HALF, 16) => down_strip::<HALF, 16>(lines, &by, x, width, out),
        (HALF, 8) => down_strip::<HALF, 8>(lines, &by, x, width, out),
        (HALF, _) => down_strip::<HALF, 4>(lines, &by, x, width, out),
        (QUARTER, 16) => down_strip::<QUARTER, 16>(lines, &by, x, width, out),
        (QUARTER, 8) => down_strip::<QUARTER, 8>(lines, &by, x, width, out),
        (QUARTER, _) => down_strip::<QUARTER, 4>(lines, &by, x, width, out),
        (MIRRORED, 16) => down_strip::<MIRRORED, 16>(lines, &by, x, width, out),
        (MIRRORED, 8) => down_strip::<MIRRORED, 8>(lines, &by, x, width, out),
        (MIRRORED, _) => down_strip::<MIRRORED, 4>(lines, &by, x, width, out),
        (_, 16) => down_strip::<SHORT, 16>(lines, &by, x, width, out),
        (_, 8) => down_strip::<SHORT, 8>(lines, &by, x, width, out),
        (_, _) => down_strip::<SHORT, 4>(lines, &by, x, width, out),
    });
}

/// The strip of [`down`] of `N` columns from column `x` on, each line read once. Not inlined,
/// like [`across_strip`].
#[inline(never)]
#[target_feature(enable = "neon")]
fn down_strip<const KIND: u8, const N: usize>(
    lines: &[&[u8]],
    by: &[uint8x16_t; 8],
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    let (by, zero) = (*by, vdupq_n_u8(0));
    let lines = lines.iter().map(|line| match part::<u8, N>(line, x) {
        Some(from) => bytes(from),
        None => zero,
    });
    windows(lines, zero, width, out, |v, out| {
        if let Some(out) = out.get_mut(x..).and_then(<[i16]>::first_chunk_mut) {
            let sums = if N == 16 {
                sums::<KIND, true>(v, &by)
            } else {
                sums::<KIND, false>(v, &by)
            };
            put::<N>(sums, out);
        }
    });
}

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
pub(super) fn across_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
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
pub(super) fn down_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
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

/// [`crate::inter::again_twin`], for blocks 4 or at least 8 across.
#[target_feature(enable = "neon")]
pub(super) fn down_again(from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let (kind, _) = kind(taps);
    if kind == SHORT {
        again::<true>(from, taps, width, out);
    } else {
        again::<false>(from, taps, width, out);
    }
}

#[inline]
#[target_feature(enable = "neon")]
fn again<const SHORT: bool>(from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    let taps = load(&taps.map(|t| t as i16));
    strips(width, |x, columns| match columns {
        16 => {
            again_eight::<SHORT, 8>(from, taps, x, width, out);
            again_eight::<SHORT, 8>(from, taps, x + 8, width, out);
        }
        8 => again_eight::<SHORT, 8>(from, taps, x, width, out),
        _ => again_eight::<SHORT, 4>(from, taps, x, width, out),
    });
}

#[inline]
#[target_feature(enable = "neon")]
fn again_eight<const SHORT: bool, const N: usize>(
    from: &[i16],
    taps: int16x8_t,
    x: usize,
    width: usize,
    out: &mut [i16],
) {
    let zero = vdupq_n_s16(0);
    let lines = from.chunks_exact(width);
    let lines = lines.map(|line| match part::<i16, N>(line, x) {
        Some(from) => numbers(from),
        None => zero,
    });
    windows(lines, zero, width, out, |v, out| {
        let [a, b, c, d, e, f, g, h] = *v;
        let mut low = vmull_laneq_s16::<2>(vget_low_s16(c), taps);
        let mut high = vmull_high_laneq_s16::<2>(c, taps);
        macro_rules! add {
            ($($k:literal $v:ident)*) => {$(
                low = vmlal_laneq_s16::<$k>(low, vget_low_s16($v), taps);
                high = vmlal_high_laneq_s16::<$k>(high, $v, taps);
            )*};
        }
        add!(3 d 4 e 5 f);
        if !SHORT {
            add!(0 a 1 b 6 g 7 h);
        }
        // The 16 bits above the lowest six, as the twin cuts them.
        let sums = vshrn_high_n_s32::<6>(vshrn_n_s32::<6>(low), high);
        if let Some(out) = out.get_mut(x..).and_then(<[i16]>::first_chunk_mut) {
            put::<N>([sums; 2], out);
        }
    });
}
