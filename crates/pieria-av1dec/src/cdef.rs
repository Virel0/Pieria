//! CDEF (7.15): each 8x8 block's direction found from its luma, and its samples filtered
//! along that direction and across it, by the strengths its 64x64 block chose.

use pieria_av1_tables::{CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR, DIV_TABLE};

use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane};
use crate::tools::{Tool, Tools};
use crate::util::{at, floor_log2};

/// The CDEF direction process: `yDir` and `var` of the 8x8 luma block at (`x0`, `y0`).
pub(crate) fn direction(luma: &Plane, x0: usize, y0: usize, depth: u32) -> (usize, i32) {
    let mut partial = [[0i32; 15]; 8];
    for i in 0..8usize {
        for (j, &s) in luma.row(x0, y0 + i, 8).iter().enumerate() {
            let x = i32::from(s >> (depth - 8)) - 128;
            let places = [
                i + j,
                i + j / 2,
                i,
                3 + i - j / 2,
                7 + i - j,
                3 - i / 2 + j,
                j,
                i / 2 + j,
            ];
            for (line, place) in partial.iter_mut().zip(places) {
                if let Some(slot) = line.get_mut(place) {
                    *slot += x;
                }
            }
        }
    }
    let div = |i: usize| i32::from(at(&DIV_TABLE, i));
    let square = |d: usize, i: usize| {
        let v = at(&at(&partial, d), i);
        v * v
    };
    let mut cost = [0i32; 8];
    for i in 0..8 {
        cost[2] += square(2, i);
        cost[6] += square(6, i);
    }
    cost[2] *= div(8);
    cost[6] *= div(8);
    for i in 0..7 {
        cost[0] += (square(0, i) + square(0, 14 - i)) * div(i + 1);
        cost[4] += (square(4, i) + square(4, 14 - i)) * div(i + 1);
    }
    cost[0] += square(0, 7) * div(8);
    cost[4] += square(4, 7) * div(8);
    for i in (1..8).step_by(2) {
        let mut c: i32 = (0..5).map(|j| square(i, 3 + j)).sum();
        c *= div(8);
        for j in 0..3 {
            c += (square(i, j) + square(i, 10 - j)) * div(2 * j + 2);
        }
        if let Some(slot) = cost.get_mut(i) {
            *slot = c;
        }
    }
    let (mut best, mut dir) = (0, 0);
    for (i, &c) in cost.iter().enumerate() {
        if c > best {
            (best, dir) = (c, i);
        }
    }
    (dir, (best - at(&cost, (dir + 4) & 7)) >> 10)
}

/// `constrain( diff, threshold, damping )`.
pub(crate) fn constrain(diff: i32, threshold: i32, damping: i32) -> i32 {
    if threshold == 0 {
        return 0;
    }
    let adjust = (damping - floor_log2(threshold as u32) as i32).max(0);
    let magnitude = (threshold - (diff.abs() >> adjust.min(31))).clamp(0, diff.abs());
    if diff < 0 { -magnitude } else { magnitude }
}

/// What one plane of an 8x8 block is filtered with.
#[derive(Debug, Clone, Copy)]
struct Strengths {
    pri: i32,
    sec: i32,
    damping: i32,
    dir: usize,
}

/// The CDEF filter process for one plane of the 8x8 block at 4x4 block (`r`, `c`): reads
/// `from`, the frame before CDEF, and writes `to`.
fn filter_block(
    f: &FrameCtx<'_>,
    from: &Plane,
    to: &mut Plane,
    plane: usize,
    at4: [usize; 2],
    s: Strengths,
) {
    let (sub_x, sub_y) = f.sub(plane);
    let shift = f.bit_depth - 8;
    let (x0, y0) = ((at4[1] * 4) >> sub_x, (at4[0] * 4) >> sub_y);
    let (w, h) = (8usize >> sub_x, 8usize >> sub_y);
    let parity = ((s.pri >> shift) & 1) as usize;
    // A sample `k` + 1 steps along direction `dir`, forwards or backwards, if it lies in the
    // frame.
    let fetch = |i: usize, j: usize, dir: usize, k: usize, sign: i32| -> Option<i32> {
        let step = CDEF_DIRECTIONS.get((dir * 2 + k) * 2..(dir * 2 + k) * 2 + 2)?;
        let y = (y0 + i) as i32 + sign * i32::from(at(step, 0));
        let x = (x0 + j) as i32 + sign * i32::from(at(step, 1));
        let inside = y >= 0
            && x >= 0
            && ((y as usize) << sub_y) >> 2 < f.mi_rows
            && ((x as usize) << sub_x) >> 2 < f.mi_cols;
        inside.then(|| i32::from(from.get(x as usize, y as usize)))
    };
    for i in 0..h {
        for j in 0..w {
            let x = i32::from(from.get(x0 + j, y0 + i));
            let (mut sum, mut max, mut min) = (0, x, x);
            for k in 0..2 {
                for sign in [-1, 1] {
                    if let Some(p) = fetch(i, j, s.dir, k, sign) {
                        let tap = i32::from(at(&CDEF_PRI_TAPS, parity * 2 + k));
                        sum += tap * constrain(p - x, s.pri, s.damping);
                        (max, min) = (max.max(p), min.min(p));
                    }
                    for dir in [(s.dir + 6) & 7, (s.dir + 2) & 7] {
                        if let Some(p) = fetch(i, j, dir, k, sign) {
                            let tap = i32::from(at(&CDEF_SEC_TAPS, parity * 2 + k));
                            sum += tap * constrain(p - x, s.sec, s.damping);
                            (max, min) = (max.max(p), min.min(p));
                        }
                    }
                }
            }
            let filtered = x + ((8 + sum - i32::from(sum < 0)) >> 4);
            to.set(x0 + j, y0 + i, filtered.clamp(min, max) as u16);
        }
    }
}

/// The CDEF block process for the 8x8 block at 4x4 block (`r`, `c`), whose 64x64 block read
/// `idx`.
fn cdef_block(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    from: &Picture,
    to: &mut Picture,
    at4: [usize; 2],
    idx: usize,
    tools: &mut Tools,
) {
    let [r, c] = at4;
    let skip = [(r, c), (r + 1, c), (r, c + 1), (r + 1, c + 1)]
        .iter()
        .all(|&(row, col)| mi.get(col, row).skip);
    if skip {
        return;
    }
    let cdef = &f.hdr.cdef;
    let shift = f.bit_depth - 8;
    let [luma, ..] = &from.planes;
    let (y_dir, var) = direction(luma, c * 4, r * 4, f.bit_depth);
    let damping = i32::from(cdef.cdef_damping_minus_3) + 3 + shift as i32;
    let pri = i32::from(at(&cdef.cdef_y_pri_strength, idx)) << shift;
    let sec = i32::from(at(&cdef.cdef_y_sec_strength, idx)) << shift;
    let var_strength = if var >> 6 != 0 {
        floor_log2((var >> 6) as u32).min(12) as i32
    } else {
        0
    };
    let luma_strengths = Strengths {
        pri: if var != 0 {
            (pri * (4 + var_strength) + 8) >> 4
        } else {
            0
        },
        sec,
        damping,
        dir: if pri == 0 { 0 } else { y_dir },
    };
    tools.hit(Tool::Cdef);
    if let (Some(from), Some(to)) = (from.planes.first(), to.planes.first_mut()) {
        filter_block(f, from, to, 0, at4, luma_strengths);
    }
    if f.num_planes == 1 {
        return;
    }
    let pri = i32::from(at(&cdef.cdef_uv_pri_strength, idx)) << shift;
    let chroma = Strengths {
        pri,
        sec: i32::from(at(&cdef.cdef_uv_sec_strength, idx)) << shift,
        damping: damping - 1,
        dir: if pri == 0 {
            0
        } else {
            usize::from(at(&CDEF_UV_DIR, (f.sub_x * 2 + f.sub_y) * 8 + y_dir))
        },
    };
    for plane in 1..3 {
        if let (Some(from), Some(to)) = (from.planes.get(plane), to.planes.get_mut(plane)) {
            filter_block(f, from, to, plane, at4, chroma);
        }
    }
}

/// The CDEF process: `to`, a copy of `from`, takes the filtered samples of every 8x8 block
/// whose 64x64 block read a `cdef_idx`.
pub(crate) fn cdef(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    cdef_idx: &Grid<i8>,
    from: &Picture,
    to: &mut Picture,
    tools: &mut Tools,
) {
    for r in (0..f.mi_rows).step_by(2) {
        for c in (0..f.mi_cols).step_by(2) {
            let idx = cdef_idx.get(c / 16, r / 16);
            if let Ok(idx) = usize::try_from(idx) {
                cdef_block(f, mi, from, to, [r, c], idx, tools);
            }
        }
    }
}

#[cfg(test)]
mod tests;
