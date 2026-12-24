//! CDEF (7.15): each 8x8 block's direction found from its luma, and its samples filtered
//! along that direction and across it, by the strengths its 64x64 block chose.
//!
//! The frame is filtered in place, a line of 8x8 blocks after another. The filter reads the
//! frame as it was before CDEF, two samples past a block each way: a line's rows are copied
//! before it is filtered, with the two rows below, and the last two of them serve the next
//! line, whose rows above have changed by then.

use pieria_av1_tables::{CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR};
use pieria_core::{Error, Limits};

use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane, Sample};
use crate::simd::cdef::{ABSENT, Block, Taps, filter};
use crate::tools::{Tool, Tools};
use crate::util::{at, floor_log2};

/// What the square of the sum of each line of a direction is multiplied by: 840 over how many
/// samples the line has, as `Div_Table` holds it, for the directions along rows or columns,
/// the diagonal ones and those between.
const STRAIGHT: [i32; 16] = [
    105, 105, 105, 105, 105, 105, 105, 105, 0, 0, 0, 0, 0, 0, 0, 0,
];
const DIAGONAL: [i32; 16] = [
    840, 420, 280, 210, 168, 140, 120, 105, 120, 140, 168, 210, 280, 420, 840, 0,
];
const BETWEEN: [i32; 16] = [
    420, 210, 140, 105, 105, 105, 105, 105, 140, 210, 420, 0, 0, 0, 0, 0,
];

/// Adds eight values to those of `line` from `from` on.
#[inline(always)]
fn add_eight(line: &mut [i16; 16], from: usize, values: &[i16; 8]) {
    let line = line.get_mut(from..).and_then(|line| line.first_chunk_mut());
    let line: Option<&mut [i16; 8]> = line;
    if let Some(line) = line {
        line.iter_mut().zip(values).for_each(|(p, &v)| *p += v);
    }
}

/// The CDEF direction process: `yDir` and `var` of the 8x8 luma block at (`x0`, `y0`).
pub(crate) fn direction<T: Sample>(
    luma: &Plane<T>,
    x0: usize,
    y0: usize,
    depth: u32,
) -> (usize, i32) {
    // `partial`: the sums of the samples along each line of each direction. No sum of eight
    // samples of 8 bits leaves 16.
    let mut partial = [[0i16; 16]; 8];
    for i in 0..8 {
        let mut row = [0i16; 8];
        for (x, &s) in row.iter_mut().zip(luma.row(x0, y0 + i, 8)) {
            let s: u16 = s.into();
            *x = (s >> (depth - 8)) as i16 - 128;
        }
        let [a, b, c, d, e, f, g, h] = row;
        let pairs = [a + b, c + d, e + f, g + h, 0, 0, 0, 0];
        let pairs_back = [g + h, e + f, c + d, a + b, 0, 0, 0, 0];
        let back = [h, g, f, e, d, c, b, a];
        let [p0, p1, p2, p3, p4, p5, p6, p7] = &mut partial;
        add_eight(p0, i, &row);
        add_eight(p1, i, &pairs);
        p2.iter_mut()
            .skip(i)
            .take(1)
            .for_each(|p| *p = row.iter().sum());
        add_eight(p3, i, &pairs_back);
        add_eight(p4, i, &back);
        add_eight(p5, 3 - i / 2, &row);
        add_eight(p6, 0, &row);
        add_eight(p7, i / 2, &row);
    }
    let mut cost = [0i32; 8];
    for (d, (cost, line)) in cost.iter_mut().zip(&partial).enumerate() {
        let weights = match d {
            2 | 6 => &STRAIGHT,
            0 | 4 => &DIAGONAL,
            _ => &BETWEEN,
        };
        for (&p, &weight) in line.iter().zip(weights) {
            *cost += i32::from(p) * i32::from(p) * weight;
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

/// What one plane of an 8x8 block is filtered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Strengths {
    pri: i32,
    sec: i32,
    damping: i32,
    dir: usize,
    /// How much of the bit depth is past 8.
    up: u32,
}

/// The damping of a strength as [`constrained`] takes it.
fn fall(threshold: i32, damping: i32) -> u32 {
    (damping - floor_log2(threshold as u32) as i32).clamp(0, 15) as u32
}

/// The CDEF filter process for a block `W` samples wide, by the strengths `s`, not both 0:
/// its rows take the result.
fn filter_block<'a, T: Sample, const W: usize>(
    block: &Block<'_>,
    to: impl Iterator<Item = &'a mut [T]>,
    s: Strengths,
) {
    let parity = ((s.pri >> s.up) & 1) as usize;
    // How far the two samples along direction `dir` lie from the one filtered.
    let steps = |dir: usize| {
        [0, 1].map(|k| {
            let entry = |i: usize| isize::from(at(&CDEF_DIRECTIONS, ((dir & 7) * 2 + k) * 2 + i));
            entry(0) * block.stride as isize + entry(1)
        })
    };
    let weights = |table: &[u8]| [0, 1].map(|k| i16::from(at(table, parity * 2 + k)));
    let [near, far] = steps(s.dir);
    let pri = Taps {
        places: [[near], [far]],
        weights: weights(&CDEF_PRI_TAPS),
        strength: s.pri as u16,
        shift: fall(s.pri, s.damping),
    };
    let ([near, far], [near_after, far_after]) = (steps(s.dir + 6), steps(s.dir + 2));
    let sec = Taps {
        places: [[near, near_after], [far, far_after]],
        weights: weights(&CDEF_SEC_TAPS),
        strength: s.sec as u16,
        shift: fall(s.sec, s.damping),
    };
    let mut out = [[0; 8]; 8];
    match (s.pri != 0, s.sec != 0) {
        (true, true) => filter::<W, true, true>(block, &pri, &sec, &mut out),
        (true, false) => filter::<W, true, false>(block, &pri, &sec, &mut out),
        _ => filter::<W, false, true>(block, &pri, &sec, &mut out),
    }
    for (to, out) in to.zip(&out) {
        if let (Some(to), Some(out)) = (to.first_chunk_mut::<W>(), out.first_chunk::<W>()) {
            for (to, &s) in to.iter_mut().zip(out) {
                *to = T::narrow(s as i16);
            }
        } else {
            to.iter_mut()
                .zip(out)
                .for_each(|(to, &s)| *to = T::narrow(s as i16));
        }
    }
}

/// The lines of 8x8 blocks of 64 rows. The frame's rows are filtered in steps that end a line
/// before a multiple of them (`decoder/filters.rs`).
pub(crate) const LINES: usize = 8;

/// How far past a block the filter reads, and how many absent samples stand either side of a
/// plane's rows.
const REACH: usize = 2;
const MARGIN: usize = 8;

/// A plane's rows before CDEF: those of a line of blocks, and [`REACH`] either side.
#[derive(Debug, Default)]
struct Before {
    lines: Vec<u16>,
    stride: usize,
    /// The rows of a line of blocks.
    rows: usize,
    /// The line held, if any.
    line: Option<usize>,
}

impl Before {
    fn new(width: usize, rows: usize, limits: &Limits) -> Result<Self, Error> {
        let stride = width + 2 * MARGIN;
        let len = stride * (rows + 2 * REACH);
        limits.allocation(len as u64 * 2, 0)?;
        Ok(Self {
            lines: vec![ABSENT; len],
            stride,
            rows,
            line: None,
        })
    }

    /// Takes line `line` of blocks from `plane`, of which `width` by `height` samples are in
    /// the frame's blocks.
    fn load<T: Sample>(&mut self, plane: &Plane<T>, line: usize, width: usize, height: usize) {
        let top = line * self.rows;
        // The rows above: the line held has them as they were, if it is the one above; if
        // not, that line wasn't filtered and they are in the plane still.
        let kept = self.line == line.checked_sub(1) && line > 0;
        if kept {
            let last = self.rows * self.stride;
            self.lines.copy_within(last..last + REACH * self.stride, 0);
        }
        self.line = Some(line);
        let skipped = if kept { REACH } else { 0 };
        let rows = self.lines.chunks_exact_mut(self.stride).enumerate();
        for (i, row) in rows.skip(skipped) {
            let y = (top + i).wrapping_sub(REACH);
            let to = row.get_mut(MARGIN..MARGIN + width).unwrap_or_default();
            if y < height {
                let from = plane.row(0, y, to.len());
                to.iter_mut().zip(from).for_each(|(to, &s)| *to = s.into());
            } else {
                to.fill(ABSENT);
            }
        }
    }
}

/// What CDEF keeps from one line of blocks to the next.
#[derive(Debug, Default)]
pub(crate) struct Cdef {
    before: [Before; 3],
}

/// What a 64x64 block's `cdef_idx` chose for a plane: its strengths at the frame's depth.
fn chosen(f: &FrameCtx<'_>, idx: usize) -> [[i32; 2]; 2] {
    let cdef = &f.hdr.cdef;
    [
        [&cdef.cdef_y_pri_strength, &cdef.cdef_y_sec_strength],
        [&cdef.cdef_uv_pri_strength, &cdef.cdef_uv_sec_strength],
    ]
    .map(|plane| plane.map(|strengths| i32::from(at(strengths, idx)) << (f.bit_depth - 8)))
}

/// The strengths the CDEF block process filters luma and chroma with, for the 8x8 block at
/// 4x4 block (`r`, `c`) of `luma`, whose 64x64 block read `idx`.
fn strengths<T: Sample>(
    f: &FrameCtx<'_>,
    luma: &Plane<T>,
    [r, c]: [usize; 2],
    idx: usize,
) -> [Strengths; 2] {
    let [[y_pri, y_sec], [uv_pri, uv_sec]] = chosen(f, idx);
    let up = f.bit_depth - 8;
    let damping = i32::from(f.hdr.cdef.cdef_damping_minus_3) + 3 + up as i32;
    // The direction and the variance only matter to a primary strength.
    let (y_dir, var) = if y_pri != 0 || uv_pri != 0 {
        direction(luma, c * 4, r * 4, f.bit_depth)
    } else {
        (0, 0)
    };
    let var_strength = if var >> 6 != 0 {
        floor_log2((var >> 6) as u32).min(12) as i32
    } else {
        0
    };
    let luma = Strengths {
        pri: if var != 0 {
            (y_pri * (4 + var_strength) + 8) >> 4
        } else {
            0
        },
        sec: y_sec,
        damping,
        dir: if y_pri == 0 { 0 } else { y_dir },
        up,
    };
    let chroma = Strengths {
        pri: uv_pri,
        sec: uv_sec,
        damping: damping - 1,
        dir: if uv_pri == 0 {
            0
        } else {
            usize::from(at(&CDEF_UV_DIR, (f.sub_x * 2 + f.sub_y) * 8 + y_dir))
        },
        up,
    };
    [luma, chroma]
}

impl Cdef {
    /// What CDEF needs for the frame `f` describes.
    pub(crate) fn new(f: &FrameCtx<'_>, limits: &Limits) -> Result<Self, Error> {
        let mut cdef = Self::default();
        for (plane, before) in cdef.before.iter_mut().enumerate().take(f.num_planes) {
            let (sub_x, sub_y) = f.sub(plane);
            *before = Before::new((f.mi_cols * 4) >> sub_x, 8 >> sub_y, limits)?;
        }
        Ok(cdef)
    }

    /// The CDEF process for line `line` of 8x8 blocks: those whose 64x64 block read a
    /// `cdef_idx` are filtered in `picture`. The lines of a frame come in order.
    pub(crate) fn line<T: Sample>(
        &mut self,
        f: &FrameCtx<'_>,
        mi: &Grid<Mi>,
        cdef_idx: &Grid<i8>,
        picture: &mut Picture<T>,
        line: usize,
        tools: &mut Tools,
    ) {
        let r = line * 2;
        let filtered = |c: usize| {
            let idx = usize::try_from(cdef_idx.get(c / 16, r / 16)).ok()?;
            let skip = |row: usize, col: usize| mi.get(col, row).skip;
            let skipped = skip(r, c) && skip(r + 1, c) && skip(r, c + 1) && skip(r + 1, c + 1);
            (!skipped).then_some((c, idx))
        };
        let mut blocks = (0..f.mi_cols).step_by(2).filter_map(filtered).peekable();
        // The last line of a step is held even so: loop restoration changes its rows in place
        // before the next line reads the two last of them.
        if blocks.peek().is_none() && line % LINES != LINES - 2 {
            return;
        }
        for (plane, before) in self.before.iter_mut().enumerate().take(f.num_planes) {
            let (sub_x, sub_y) = f.sub(plane);
            let (width, height) = ((f.mi_cols * 4) >> sub_x, (f.mi_rows * 4) >> sub_y);
            if let Some(from) = picture.planes.get(plane) {
                before.load(from, line, width, height);
            }
        }
        for (c, idx) in blocks {
            tools.hit(Tool::Cdef);
            let [luma, ..] = &picture.planes;
            let [luma, chroma] = strengths(f, luma, [r, c], idx);
            let planes = picture.planes.iter_mut().zip(&self.before);
            for (plane, (to, before)) in planes.enumerate().take(f.num_planes) {
                let s = if plane == 0 { luma } else { chroma };
                if s.pri == 0 && s.sec == 0 {
                    continue;
                }
                let (sub_x, _) = f.sub(plane);
                let (x, w) = ((c * 4) >> sub_x, 8 >> sub_x);
                let from = REACH * before.stride + MARGIN + x;
                let rows = to.rows_mut(x, line * before.rows, w, before.rows);
                let block = Block {
                    lines: &before.lines,
                    stride: before.stride,
                    from,
                    height: before.rows,
                };
                if w == 8 {
                    filter_block::<T, 8>(&block, rows, s);
                } else {
                    filter_block::<T, 4>(&block, rows, s);
                }
            }
        }
    }
}

#[cfg(test)]
use by_the_book::constrain;

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
