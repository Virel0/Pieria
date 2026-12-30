//! Forming a prediction (`crate::simd::lines`) with NEON: a line of 8 or 16 samples at a time,
//! a half-sample position's mean of two by URHADD, which is `(a + b + 1) >> 1` exactly, and of
//! four in 16 bits, narrowed by a rounding shift, `(s + 2) >> 2`.

use std::arch::aarch64::{
    uint8x16_t, uint16x8_t, vaddl_high_u8, vaddl_u8, vaddq_u16, vcombine_u8, vdup_n_u8, vdupq_n_u8,
    vdupq_n_u16, vget_high_u8, vget_lane_u64, vget_low_u8, vhaddq_u8, vld1_u8, vld1q_u8,
    vreinterpret_u64_u8, vreinterpretq_p128_u8, vrhaddq_u8, vrshrn_n_u16, vshrn_n_u16,
};

use crate::predict::{Target, View};
use crate::simd::rows::Rows;

/// The samples of `line`, 8 or 16, in the low lanes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load<const W: usize>(line: [u8; W]) -> uint8x16_t {
    if let Some(v) = line.first_chunk::<16>() {
        // SAFETY: `v` holds the 16 samples this reads.
        unsafe { vld1q_u8(v.as_ptr()) }
    } else if let Some(v) = line.first_chunk::<8>() {
        // SAFETY: `v` holds the 8 samples this reads.
        unsafe { vcombine_u8(vld1_u8(v.as_ptr()), vdup_n_u8(0)) }
    } else {
        vdupq_n_u8(0)
    }
}

/// The low `W` lanes of `v`, 8 or 16.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn low<const W: usize>(v: uint8x16_t) -> [u8; W] {
    let mut out = [0; W];
    if let Some(out) = out.first_chunk_mut::<16>() {
        *out = vreinterpretq_p128_u8(v).to_le_bytes();
    } else if let Some(out) = out.first_chunk_mut::<8>() {
        *out = vget_lane_u64::<0>(vreinterpret_u64_u8(vget_low_u8(v))).to_le_bytes();
    }
    out
}

/// The sums of `a`'s and `b`'s samples in 16 bits: lanes 0 to 7, then 8 to 15.
#[inline]
#[target_feature(enable = "neon")]
fn pair(a: uint8x16_t, b: uint8x16_t) -> [uint16x8_t; 2] {
    [
        vaddl_u8(vget_low_u8(a), vget_low_u8(b)),
        vaddl_high_u8(a, b),
    ]
}

/// `(a + b + c + d + 2) >> 2` in each lane, or with `DOWN` a 1 for the 2, from the sums [`pair`] gives of `a` and `b`, and of
/// `c` and `d`.
#[inline]
#[target_feature(enable = "neon")]
fn mean_pairs<const DOWN: bool>([a, b]: [uint16x8_t; 2], [c, d]: [uint16x8_t; 2]) -> uint8x16_t {
    let (low, high) = (vaddq_u16(a, c), vaddq_u16(b, d));
    if DOWN {
        let one = vdupq_n_u16(1);
        let quarter = |s| vshrn_n_u16::<2>(vaddq_u16(s, one));
        vcombine_u8(quarter(low), quarter(high))
    } else {
        vcombine_u8(vrshrn_n_u16::<2>(low), vrshrn_n_u16::<2>(high))
    }
}

/// `(a + b + 1) >> 1` in each lane, or with `DOWN` `(a + b) >> 1`.
#[inline]
#[target_feature(enable = "neon")]
fn mean<const DOWN: bool>(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
    if DOWN {
        vhaddq_u8(a, b)
    } else {
        vrhaddq_u8(a, b)
    }
}

/// The lines of a prediction, `height` of them, each made by `put` from the samples `load`
/// gives of a line, those a sample to the right where it is told so: with a half-sample position
/// down, each line's samples, or their sums across, serve as the next line's top.
#[inline]
#[target_feature(enable = "neon")]
fn each<const DOWN: bool, const HX: bool, const HY: bool>(
    height: usize,
    load: impl Fn(usize, bool) -> uint8x16_t,
    mut put: impl FnMut(usize, uint8x16_t),
) {
    match (HX, HY) {
        (false, true) => {
            let mut top = load(0, false);
            for j in 0..height {
                let bottom = load(j + 1, false);
                put(j, mean::<DOWN>(top, bottom));
                top = bottom;
            }
        }
        (true, true) => {
            let mut top = pair(load(0, false), load(0, true));
            for j in 0..height {
                let bottom = pair(load(j + 1, false), load(j + 1, true));
                put(j, mean_pairs::<DOWN>(top, bottom));
                top = bottom;
            }
        }
        _ => {
            for j in 0..height {
                let p = load(j, false);
                put(
                    j,
                    if HX {
                        mean::<DOWN>(p, load(j, true))
                    } else {
                        p
                    },
                );
            }
        }
    }
}

/// The lines a prediction `height` lines high reads from (x, y) of `src`, one more for a half-sample
/// position down (`hy`), and the same a sample to the right for one across (`hx`), if they are
/// all in the plane.
#[inline(always)]
fn read<'a, const W: usize>(
    src: &View<'a>,
    (x, y): (usize, usize),
    height: usize,
    (hx, hy): (bool, bool),
) -> Option<[Rows<'a, W>; 2]> {
    let first = src.start + y * src.stride + x;
    let count = height + usize::from(hy);
    let from = |first| Rows::over(src.data, first, src.stride, count);
    Some([from(first)?, from(first + usize::from(hx))?])
}

/// `crate::predict::width` for blocks `W` samples wide, the flags fixed. Every sample read is
/// checked to be in `src` before the first line, and every line's place in `t`; where they
/// aren't, the twin does the work, stopping where it stops.
#[inline]
#[target_feature(enable = "neon")]
fn lines<const W: usize, const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    t: &mut Target<'_>,
) {
    let (Some([near, next]), Some(mut out)) = (
        read::<W>(src, (x, y), t.height, (HX, HY)),
        Rows::<W, &mut [u8]>::new(t.data, t.offset, t.stride, t.height),
    ) else {
        crate::predict::width::<W, DOWN>(src, x, y, (HX, HY, AVG), t);
        return;
    };
    let from = |j: usize, right: bool| load(if right { next.row(j) } else { near.row(j) });
    let put = |j: usize, line: uint8x16_t| {
        let line = if AVG {
            vrhaddq_u8(load(out.row(j)), line)
        } else {
            line
        };
        out.put(j, low(line));
    };
    each::<DOWN, HX, HY>(t.height, from, put);
}

/// `crate::predict::width` for two blocks 8 samples wide at the same place in two planes of
/// the same shape, the flags fixed: both chroma planes, a line of each in one register. Where
/// a read or a line's place isn't in its plane, the twin does the work for each plane.
#[inline]
#[target_feature(enable = "neon")]
fn lines_pair<const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    [cb_src, cr_src]: [&View<'_>; 2],
    x: usize,
    y: usize,
    [cb_t, cr_t]: [&mut Target<'_>; 2],
) {
    let same = cb_src.start == cr_src.start
        && cb_src.stride == cr_src.stride
        && (cb_t.offset, cb_t.stride, cb_t.height) == (cr_t.offset, cr_t.stride, cr_t.height);
    let height = cb_t.height;
    let reads = [cb_src, cr_src].map(|src| read::<8>(src, (x, y), height, (HX, HY)));
    let writes = (
        Rows::<8, &mut [u8]>::new(cb_t.data, cb_t.offset, cb_t.stride, height),
        Rows::<8, &mut [u8]>::new(cr_t.data, cr_t.offset, cr_t.stride, height),
    );
    let ([Some(cb), Some(cr)], (Some(mut to_cb), Some(mut to_cr)), true) = (reads, writes, same)
    else {
        crate::predict::width::<8, DOWN>(cb_src, x, y, (HX, HY, AVG), cb_t);
        crate::predict::width::<8, DOWN>(cr_src, x, y, (HX, HY, AVG), cr_t);
        return;
    };
    let ([cb, cb_next], [cr, cr_next]) = (cb, cr);
    let from = |j: usize, right: bool| {
        let (cb, cr) = if right {
            (cb_next.row(j), cr_next.row(j))
        } else {
            (cb.row(j), cr.row(j))
        };
        vcombine_u8(vget_low_u8(load(cb)), vget_low_u8(load(cr)))
    };
    let put = |j: usize, line: uint8x16_t| {
        let line = if AVG {
            let held = vcombine_u8(
                vget_low_u8(load(to_cb.row(j))),
                vget_low_u8(load(to_cr.row(j))),
            );
            vrhaddq_u8(held, line)
        } else {
            line
        };
        to_cb.put(j, low(line));
        to_cr.put(j, low(vcombine_u8(vget_high_u8(line), vget_low_u8(line))));
    };
    each::<DOWN, HX, HY>(height, from, put);
}

/// [`lines_pair`] for the flags.
#[target_feature(enable = "neon")]
pub(super) fn width_pair<const DOWN: bool>(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    match flags {
        (false, false, false) => lines_pair::<DOWN, false, false, false>(src, x, y, t),
        (true, false, false) => lines_pair::<DOWN, true, false, false>(src, x, y, t),
        (false, true, false) => lines_pair::<DOWN, false, true, false>(src, x, y, t),
        (true, true, false) => lines_pair::<DOWN, true, true, false>(src, x, y, t),
        (false, false, true) => lines_pair::<DOWN, false, false, true>(src, x, y, t),
        (true, false, true) => lines_pair::<DOWN, true, false, true>(src, x, y, t),
        (false, true, true) => lines_pair::<DOWN, false, true, true>(src, x, y, t),
        (true, true, true) => lines_pair::<DOWN, true, true, true>(src, x, y, t),
    }
}

/// `crate::predict::width` with NEON.
#[target_feature(enable = "neon")]
pub(super) fn width<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    match flags {
        (false, false, false) => lines::<W, DOWN, false, false, false>(src, x, y, t),
        (true, false, false) => lines::<W, DOWN, true, false, false>(src, x, y, t),
        (false, true, false) => lines::<W, DOWN, false, true, false>(src, x, y, t),
        (true, true, false) => lines::<W, DOWN, true, true, false>(src, x, y, t),
        (false, false, true) => lines::<W, DOWN, false, false, true>(src, x, y, t),
        (true, false, true) => lines::<W, DOWN, true, false, true>(src, x, y, t),
        (false, true, true) => lines::<W, DOWN, false, true, true>(src, x, y, t),
        (true, true, true) => lines::<W, DOWN, true, true, true>(src, x, y, t),
    }
}
