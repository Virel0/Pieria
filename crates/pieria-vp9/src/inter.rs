//! The inter prediction process (8.5.2): a block's motion vector clamped and scaled to its
//! reference frame, and the block interpolated from that frame's samples.

pub(crate) mod taps;
pub(crate) mod walk;

use taps::Block;

use crate::picture::{Done, Sample, Shared};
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
    /// The scale from a frame to a reference frame of its size.
    const SAME: Self = Self {
        x: 1 << REF_SCALE_SHIFT,
        y: 1 << REF_SCALE_SHIFT,
    };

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
#[inline]
pub(crate) fn scale_mv(scale: Scale, [x, y]: [usize; 2], sub: [usize; 2], mv: [i32; 2]) -> Start {
    if scale == Scale::SAME {
        return Start {
            x: ((x as i64) << 4) + i64::from(mv[1]),
            y: ((y as i64) << 4) + i64::from(mv[0]),
            step_x: 16,
            step_y: 16,
        };
    }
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

/// The least samples a row of the buffers holds, so that a register reads the rows of the
/// narrowest blocks too.
const LEAST: usize = 8;

/// Buffers of the block inter prediction process.
pub(crate) struct Scratch<T> {
    /// The samples a block is filtered from, where they reach past the reference's edges or
    /// the reference is of another size.
    window: Vec<T>,
    /// `intermediate`.
    mid: Vec<T>,
}

impl<T: Sample> Default for Scratch<T> {
    fn default() -> Self {
        Self {
            window: vec![T::default(); (64 * 5 + 8) * MOST_ROWS],
            mid: vec![T::default(); 64 * MOST_ROWS],
        }
    }
}

/// Samples to filter: rows `stride` apart.
#[derive(Clone, Copy)]
struct Rows<'a, T> {
    data: &'a [T],
    stride: usize,
}

impl<'a, T> Rows<'a, T> {
    /// Row `y` from column `x` on.
    #[inline(always)]
    fn row(&self, x: usize, y: usize) -> &'a [T] {
        self.data.get(y * self.stride + x..).unwrap_or_default()
    }
}

/// The samples a block reads of `plane`, whose last sample is at `last`: `wide` by `high`
/// from (`x0`, `y0`), which may lie outside the plane, where the nearest sample of it
/// stands. They are the plane's own where it holds them all and they are final, a
/// copy otherwise.
fn window<'a, T: Sample>(
    plane: &'a Done<T>,
    last: [usize; 2],
    [x0, y0]: [i64; 2],
    [wide, high]: [usize; 2],
    copy: &'a mut [T],
) -> Rows<'a, T> {
    let inside = x0 >= 0
        && y0 >= 0
        && x0 as usize + wide <= last[0] + 1
        && y0 as usize + high <= last[1] + 1;
    if inside {
        let data = plane.rest(x0 as usize, y0 as usize);
        if data.len() >= (high.max(1) - 1) * plane.stride + wide {
            return Rows {
                data,
                stride: plane.stride,
            };
        }
    }
    let wide = wide.max(LEAST);
    let copy = copy.get_mut(..wide * high).unwrap_or_default();
    for (r, out) in copy.chunks_exact_mut(wide.max(1)).enumerate() {
        let y = (y0 + r as i64).clamp(0, last[1] as i64) as usize;
        let line = plane.row(0, y, last[0] + 1);
        let edge = line.last().copied().unwrap_or_default();
        // The part of the row the plane holds, between copies of its first and last samples.
        let before = (-x0).clamp(0, wide as i64) as usize;
        let from = x0.max(0) as usize;
        let held = line.get(from..).unwrap_or_default();
        let (left, rest) = out.split_at_mut(before);
        left.fill(line.first().copied().unwrap_or_default());
        let n = held.len().min(rest.len());
        let (middle, right) = rest.split_at_mut(n);
        middle.copy_from_slice(held.get(..n).unwrap_or_default());
        right.fill(edge);
    }
    Rows {
        data: copy,
        stride: wide,
    }
}

/// Copies `h` rows of `W` samples: of a width known when compiled, a row is a few registers
/// and no call.
fn copy_rows<T: Sample, const W: usize>(
    src: Rows<'_, T>,
    (dst, stride): (&mut [T], usize),
    h: usize,
) {
    for (y, line) in dst.chunks_mut(stride.max(1)).take(h).enumerate() {
        let from = src.row(0, y).first_chunk::<W>();
        if let (Some(line), Some(from)) = (line.first_chunk_mut(), from) {
            *line = *from;
        }
    }
}

/// The block inter prediction process (8.5.2.4) from a reference frame of the frame's
/// size: the filters left out at a whole sample, where each is its middle tap alone.
fn unscaled<T: Sample>(
    plane: &Done<T>,
    last: [usize; 2],
    at: Start,
    shape: Shape,
    scratch: &mut Scratch<T>,
    out: Rows<'_, ()>,
    dst: &mut [T],
) {
    let [w, h] = shape.size;
    let filters = row(&SUBPEL_FILTERS, usize::from(shape.filter));
    let max = (1 << shape.bit_depth) - 1;
    let (fx, fy) = ((at.x & 15) as usize, (at.y & 15) as usize);
    let (mx, my) = (if fx > 0 { 3 } else { 0 }, if fy > 0 { 3 } else { 0 });
    let origin = [(at.x >> 4) - mx as i64, (at.y >> 4) - my as i64];
    let size = [
        w + if fx > 0 { 7 } else { 0 },
        h + if fy > 0 { 7 } else { 0 },
    ];
    let Scratch { window: copy, mid } = scratch;
    let src = window(plane, last, origin, size, copy);
    let one_way = |from: (&[T], usize), step: usize, taps, to: (&mut [T], usize), size| {
        let block = Block {
            src: from.0,
            src_stride: from.1,
            step,
            taps,
            out: to.0,
            out_stride: to.1,
            size,
        };
        T::eight_tap(block, max);
    };
    match (fx > 0, fy > 0) {
        (false, false) => {
            let to = (dst, out.stride);
            match w {
                4 => copy_rows::<T, 4>(src, to, h),
                8 => copy_rows::<T, 8>(src, to, h),
                16 => copy_rows::<T, 16>(src, to, h),
                32 => copy_rows::<T, 32>(src, to, h),
                _ => copy_rows::<T, 64>(src, to, h),
            }
        }
        (true, false) => one_way(
            (src.data, src.stride),
            1,
            row(filters, fx),
            (dst, out.stride),
            [w, h],
        ),
        (false, true) => {
            one_way(
                (src.data, src.stride),
                src.stride,
                row(filters, fy),
                (dst, out.stride),
                [w, h],
            );
        }
        (true, true) => {
            let wide = w.max(LEAST);
            let Some(mid) = mid.get_mut(..wide * (h + 7)) else {
                return;
            };
            one_way(
                (src.data, src.stride),
                1,
                row(filters, fx),
                (&mut *mid, wide),
                [w, h + 7],
            );
            let to = (dst, out.stride);
            one_way((&*mid, wide), wide, row(filters, fy), to, [w, h]);
        }
    }
}

/// The block inter prediction process (8.5.2.4) as the specification words it, for a
/// reference frame of any size.
fn scaled<T: Sample>(
    plane: &Done<T>,
    last: [usize; 2],
    at: Start,
    shape: Shape,
    scratch: &mut Scratch<T>,
    out: Rows<'_, ()>,
    dst: &mut [T],
) {
    let [w, h] = shape.size;
    let filters = row(&SUBPEL_FILTERS, usize::from(shape.filter));
    let max = (1 << shape.bit_depth) - 1;
    let rows = ((((h as i64 - 1) * at.step_y + 15) >> 4) + 8) as usize;
    // The window: the columns from the first sample's third to its left to the last
    // sample's fourth to its right, for each of `rows` rows from the third above.
    let wide = ((((w as i64 - 1) * at.step_x + (at.x & 15)) >> 4) + 8) as usize;
    let Scratch {
        window: copy, mid, ..
    } = scratch;
    let origin = [(at.x >> 4) - 3, (at.y >> 4) - 3];
    let src = window(plane, last, origin, [wide, rows], copy);
    let Some(mid) = mid.get_mut(..w * rows) else {
        return;
    };
    for (r, line) in mid.chunks_exact_mut(w).enumerate() {
        let from = src.row(0, r);
        for (c, out) in line.iter_mut().enumerate() {
            let p = (at.x & 15) + at.step_x * c as i64;
            let taps = row(filters, (p & 15) as usize);
            let from = from.get((p >> 4) as usize..).unwrap_or_default();
            let sum: i32 = taps
                .iter()
                .zip(from)
                .map(|(&t, &s)| i32::from(t) * s.get())
                .sum();
            *out = T::of(((sum + 64) >> 7).clamp(0, max));
        }
    }
    for (r, line) in dst.chunks_mut(out.stride.max(1)).take(h).enumerate() {
        let p = (at.y & 15) + at.step_y * r as i64;
        let taps = row(filters, (p & 15) as usize);
        let from = mid.get((p >> 4) as usize * w..).unwrap_or_default();
        for (c, out) in line.iter_mut().take(w).enumerate() {
            let column = from.iter().skip(c).step_by(w);
            let sum: i32 = taps
                .iter()
                .zip(column)
                .map(|(&t, &s)| i32::from(t) * s.get())
                .sum();
            *out = T::of(((sum + 64) >> 7).clamp(0, max));
        }
    }
}

/// The block inter prediction process (8.5.2.4): the block of `shape` predicted from
/// `plane` of the reference frame, whose last sample is at `last`, into the rows of `dst`,
/// `stride` apart.
pub(crate) fn block<T: Sample>(
    plane: &Done<T>,
    last: [usize; 2],
    at: Start,
    shape: Shape,
    scratch: &mut Scratch<T>,
    (dst, stride): (&mut [T], usize),
) {
    let out = Rows { data: &[], stride };
    if at.step_x == 16 && at.step_y == 16 {
        unscaled(plane, last, at, shape, scratch, out, dst);
    } else {
        scaled(plane, last, at, shape, scratch, out, dst);
    }
}

/// The last sample of `plane` of `picture`: `lastX` and `lastY`.
pub(crate) fn last_of<T: Sample>(picture: &Shared<T>, plane: usize) -> [usize; 2] {
    picture.plane_size(plane).map(|s| s.saturating_sub(1))
}
