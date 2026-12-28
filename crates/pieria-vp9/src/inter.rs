//! The inter prediction process (8.5.2): a block's motion vector clamped and scaled to its
//! reference frame, and the block interpolated from that frame's samples.

use crate::picture::{Picture, Plane, Sample};
use crate::tables::filters::SUBPEL_FILTERS;
use crate::util::{clip3, pair, row};

/// `REF_SCALE_SHIFT`.
const REF_SCALE_SHIFT: u32 = 14;

/// How a reference frame's size relates to the frame's: `xScale` and `yScale` (8.5.2.3), or
/// none where the specification doesn't allow predicting from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scale {
    pub(crate) x: i64,
    pub(crate) y: i64,
}

impl Scale {
    /// The scale from a frame of `size` to a reference frame of `reference` size.
    pub(crate) fn between(size: [usize; 2], reference: [usize; 2]) -> Option<Self> {
        let [w, h] = size.map(|s| s as i64);
        let [rw, rh] = reference.map(|s| s as i64);
        if w == 0 || h == 0 || 2 * w < rw || 2 * h < rh || w > 16 * rw || h > 16 * rh {
            return None;
        }
        Some(Self {
            x: (rw << REF_SCALE_SHIFT) / w,
            y: (rh << REF_SCALE_SHIFT) / h,
        })
    }
}

/// Where a block is predicted from: `startX`, `startY`, `stepX` and `stepY` (8.5.2.3), in
/// sixteenths of a sample.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Start {
    pub(crate) x: i64,
    pub(crate) y: i64,
    pub(crate) step_x: i64,
    pub(crate) step_y: i64,
}

/// The edges of the block that a motion vector is clamped against (8.5.2.2): the block's
/// place and size in 8x8 blocks, and the frame's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds {
    pub(crate) mi: [usize; 2],
    pub(crate) size8: [usize; 2],
    pub(crate) frame: [usize; 2],
}

/// The motion vector clamping process (8.5.2.2) for a plane subsampled by `sub`: `mv` is
/// (row, column), and so is the result, in sixteenths of a sample of the plane.
pub(crate) fn clamp_mv(mv: [i16; 2], b: &Bounds, sub: [usize; 2]) -> [i32; 2] {
    let one = |mv: i16, k: usize| {
        let s = pair(&sub, k);
        let at = pair(&b.mi, k) as i32;
        let (len, all) = (pair(&b.size8, k) as i32, pair(&b.frame, k) as i32);
        let to_start = -((at * 8) * 16) >> s;
        let to_end = (((all - len - at) * 8) * 16) >> s;
        let spel_start = (4 + ((len * 8) >> s)) << 4;
        let spel_end = spel_start - 16;
        clip3(
            to_start - spel_start,
            to_end + spel_end,
            (2 * i32::from(mv)) >> s,
        )
    };
    // Rows are clamped against the frame's height, columns against its width.
    [one(mv[0], 1), one(mv[1], 0)]
}

/// The motion vector scaling process (8.5.2.3) for the block at (`x`, `y`) of a plane
/// subsampled by `sub`.
pub(crate) fn scale_mv(scale: Scale, [x, y]: [usize; 2], sub: [usize; 2], mv: [i32; 2]) -> Start {
    let one = |at: usize, scale: i64, sub: usize, mv: i32| {
        let base = (at as i64 * scale) >> REF_SCALE_SHIFT;
        let luma = (at as i64) << sub;
        let frac = ((16 * luma * scale) >> REF_SCALE_SHIFT) & 15;
        let d = ((i64::from(mv) * scale) >> REF_SCALE_SHIFT) + frac;
        ((base << 4) + d, (16 * scale) >> REF_SCALE_SHIFT)
    };
    let (start_x, step_x) = one(x, scale.x, sub[0], mv[1]);
    let (start_y, step_y) = one(y, scale.y, sub[1], mv[0]);
    Start {
        x: start_x,
        y: start_y,
        step_x,
        step_y,
    }
}

/// A block to predict: its width and height, `interp_filter` and `BitDepth`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    pub(crate) size: [usize; 2],
    pub(crate) filter: u8,
    pub(crate) bit_depth: u32,
}

/// The most rows the first filter makes for a block: `intermediateHeight` for 64 rows at the
/// widest spacing of samples, 80 sixteenths.
const MOST_ROWS: usize = ((63 * 80 + 15) >> 4) + 8;

/// Buffers of the block inter prediction process.
pub(crate) struct Scratch {
    /// The samples a block is filtered from, where they reach past the reference's edges.
    window: Vec<i32>,
    /// `intermediate`.
    mid: Vec<i32>,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            window: vec![0; (64 * 5 + 8) * MOST_ROWS],
            mid: vec![0; 64 * MOST_ROWS],
        }
    }
}

/// The block inter prediction process (8.5.2.4): `pred`, `w` samples to a row for `h` rows,
/// from `plane` of the reference frame, whose last sample is at (`last[0]`, `last[1]`).
pub(crate) fn block<T: Sample>(
    plane: &Plane<T>,
    last: [usize; 2],
    at: Start,
    shape: Shape,
    scratch: &mut Scratch,
    pred: &mut [i32],
) {
    let [w, h] = shape.size;
    let filters = row(&SUBPEL_FILTERS, usize::from(shape.filter));
    let max = (1 << shape.bit_depth) - 1;
    let rows = ((((h as i64 - 1) * at.step_y + 15) >> 4) + 8) as usize;
    // The window: the columns from the first sample's third to its left to the last
    // sample's fourth to its right, for each of `rows` rows from the third above.
    let x0 = (at.x >> 4) - 3;
    let wide = ((((w as i64 - 1) * at.step_x + (at.x & 15)) >> 4) + 8) as usize;
    let y0 = (at.y >> 4) - 3;
    let Scratch { window, mid } = scratch;
    let (Some(window), Some(mid)) = (window.get_mut(..wide * rows), mid.get_mut(..w * rows)) else {
        return;
    };
    for (r, out) in window.chunks_exact_mut(wide).enumerate() {
        let y = clip3(0, last[1] as i32, (y0 + r as i64) as i32) as usize;
        let line = plane.row(0, y, last[0] + 1);
        for (c, out) in out.iter_mut().enumerate() {
            let x = (x0 + c as i64).clamp(0, last[0] as i64) as usize;
            *out = line.get(x).copied().unwrap_or_default().get();
        }
    }
    for (line, out) in window.chunks_exact(wide).zip(mid.chunks_exact_mut(w)) {
        for (c, out) in out.iter_mut().enumerate() {
            let p = (at.x & 15) + at.step_x * c as i64;
            let taps = row(filters, (p & 15) as usize);
            let from = line.get((p >> 4) as usize..).unwrap_or_default();
            let sum: i32 = taps.iter().zip(from).map(|(&t, &s)| i32::from(t) * s).sum();
            *out = ((sum + 64) >> 7).clamp(0, max);
        }
    }
    for (r, out) in pred.chunks_exact_mut(w).take(h).enumerate() {
        let p = (at.y & 15) + at.step_y * r as i64;
        let taps = row(filters, (p & 15) as usize);
        let from = mid.get((p >> 4) as usize * w..).unwrap_or_default();
        for (c, out) in out.iter_mut().enumerate() {
            let column = from.iter().skip(c).step_by(w);
            let sum: i32 = taps
                .iter()
                .zip(column)
                .map(|(&t, &s)| i32::from(t) * s)
                .sum();
            *out = ((sum + 64) >> 7).clamp(0, max);
        }
    }
}

/// The last sample of `plane` of `picture`: `lastX` and `lastY`.
pub(crate) fn last_of<T: Sample>(picture: &Picture<T>, plane: usize) -> [usize; 2] {
    picture.plane_size(plane).map(|s| s.saturating_sub(1))
}
