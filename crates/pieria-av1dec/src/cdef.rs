//! CDEF (7.15): each 8x8 block's direction found from its luma, and its samples filtered
//! along that direction and across it, by the strengths its 64x64 block chose.
//!
//! The frame is filtered in place, a line of 8x8 blocks after another. The filter reads the
//! frame as it was before CDEF, two samples past a block each way: a line's rows are copied
//! before it is filtered, with the two rows below, and the last two of them serve the next
//! line, whose rows above have changed by then.

use pieria_av1_tables::{CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR, DIV_TABLE};
use pieria_core::{Error, Limits};

use crate::frame::{FrameCtx, Mi};
use crate::picture::Picture;
use crate::plane::{Grid, Plane, Sample};
use crate::tools::{Tool, Tools};
use crate::util::{at, floor_log2};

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
        let pairs = [
            row[0] + row[1],
            row[2] + row[3],
            row[4] + row[5],
            row[6] + row[7],
        ];
        let mut back = row;
        back.reverse();
        let mut pairs_back = pairs;
        pairs_back.reverse();
        let add = |line: &mut [i16; 16], from: usize, values: &[i16]| {
            let line = line.get_mut(from..).unwrap_or_default();
            line.iter_mut().zip(values).for_each(|(p, &v)| *p += v);
        };
        let [p0, p1, p2, p3, p4, p5, p6, p7] = &mut partial;
        add(p0, i, &row);
        add(p1, i, &pairs);
        add(p2, i, &[row.iter().sum()]);
        add(p3, i, &pairs_back);
        add(p4, i, &back);
        add(p5, 3 - i / 2, &row);
        add(p6, 0, &row);
        add(p7, i / 2, &row);
    }
    let div = |i: usize| i32::from(at(&DIV_TABLE, i));
    let square = |line: &[i16; 16], i: usize| i32::from(at(line, i)).pow(2);
    let mut cost = [0i32; 8];
    for (d, (cost, line)) in cost.iter_mut().zip(&partial).enumerate() {
        *cost = match d {
            2 | 6 => (0..8).map(|i| square(line, i)).sum::<i32>() * div(8),
            0 | 4 => {
                let ends = |i: usize| (square(line, i) + square(line, 14 - i)) * div(i + 1);
                (0..7).map(ends).sum::<i32>() + square(line, 7) * div(8)
            }
            _ => {
                let ends = |j: usize| (square(line, j) + square(line, 10 - j)) * div(2 * j + 2);
                let middle: i32 = (0..5).map(|j| square(line, 3 + j)).sum();
                middle * div(8) + (0..3).map(ends).sum::<i32>()
            }
        };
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

/// What stands for a sample that isn't in the frame. `constrain( )` gives 0 for its
/// difference from any sample, whatever the strength; it is larger than any sample as an
/// unsigned number and smaller as a signed one, so neither limit takes it up.
const ABSENT: u16 = 0x8000;

/// `constrain( diff, threshold, damping )` of the difference of `p` from `x`, `shift` being
/// the damping less the threshold's logarithm.
#[inline(always)]
fn constrained(p: u16, x: u16, threshold: u16, shift: u32) -> i16 {
    let diff = p.abs_diff(x);
    let kept = threshold.saturating_sub(diff >> shift).min(diff) as i16;
    if p < x { -kept } else { kept }
}

/// The damping of a strength as [`constrained`] takes it.
fn fall(threshold: i32, damping: i32) -> u32 {
    (damping - floor_log2(threshold as u32) as i32).clamp(0, 15) as u32
}

/// The CDEF filter process for `W` samples of each row of a block. `lines` holds the samples
/// before CDEF, rows `stride` apart, the block starting at `from`; the rows of `to` take the
/// result. `PRI` and `SEC` say which strengths aren't 0.
///
/// With one of the two alone the limits are left out: the taps of either sum to 12 of 16, so
/// the result lies among the samples it was made of.
#[inline(always)]
fn filter_rows<'a, T: Sample, const W: usize, const PRI: bool, const SEC: bool>(
    lines: &[u16],
    stride: usize,
    from: usize,
    to: impl Iterator<Item = &'a mut [T]>,
    s: Strengths,
) {
    let parity = ((s.pri >> s.up) & 1) as usize;
    let (pri_shift, sec_shift) = (fall(s.pri, s.damping), fall(s.sec, s.damping));
    // How far the two samples along direction `dir` lie from the one filtered.
    let steps = |dir: usize| {
        [0, 1].map(|k| {
            let entry = |i: usize| isize::from(at(&CDEF_DIRECTIONS, ((dir & 7) * 2 + k) * 2 + i));
            entry(0) * stride as isize + entry(1)
        })
    };
    let (along, before, after) = (steps(s.dir), steps(s.dir + 6), steps(s.dir + 2));
    let taps = |table: &[u8], k: usize| i16::from(at(table, parity * 2 + k));
    for (i, to) in to.enumerate() {
        let start = from + i * stride;
        let row = |step: isize| -> [u16; W] {
            let row = lines.get(start.wrapping_add_signed(step)..);
            row.and_then(|r| r.first_chunk()).copied().unwrap_or([0; W])
        };
        let x = row(0);
        let (mut sum, mut max, mut min) = ([0i16; W], x.map(|v| v as i16), x);
        let mut take = |step: isize, tap: i16, strength: i32, shift: u32| {
            for step in [step, -step] {
                let p = row(step);
                for (((sum, max), min), (&p, &x)) in sum
                    .iter_mut()
                    .zip(&mut max)
                    .zip(&mut min)
                    .zip(p.iter().zip(&x))
                {
                    *sum += tap * constrained(p, x, strength as u16, shift);
                    if PRI && SEC {
                        *max = (*max).max(p as i16);
                        *min = (*min).min(p);
                    }
                }
            }
        };
        for k in 0..2 {
            if PRI {
                take(at(&along, k), taps(&CDEF_PRI_TAPS, k), s.pri, pri_shift);
            }
            if SEC {
                let tap = taps(&CDEF_SEC_TAPS, k);
                take(at(&before, k), tap, s.sec, sec_shift);
                take(at(&after, k), tap, s.sec, sec_shift);
            }
        }
        let limits = max.iter().zip(&min);
        for ((to, &x), (&sum, (&max, &min))) in to.iter_mut().zip(&x).zip(sum.iter().zip(limits)) {
            let filtered = x as i16 + ((8 + sum - i16::from(sum < 0)) >> 4);
            let limited = if PRI && SEC {
                filtered.min(max).max(min as i16)
            } else {
                filtered
            };
            *to = T::new(limited.into());
        }
    }
}

/// [`filter_rows`] for the strengths `s`, not both 0, of a block `W` samples wide.
fn filter_block<'a, T: Sample, const W: usize>(
    lines: &[u16],
    stride: usize,
    from: usize,
    to: impl Iterator<Item = &'a mut [T]>,
    s: Strengths,
) {
    match (s.pri != 0, s.sec != 0) {
        (true, true) => filter_rows::<T, W, true, true>(lines, stride, from, to, s),
        (true, false) => filter_rows::<T, W, true, false>(lines, stride, from, to, s),
        _ => filter_rows::<T, W, false, true>(lines, stride, from, to, s),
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
                if w == 8 {
                    filter_block::<T, 8>(&before.lines, before.stride, from, rows, s);
                } else {
                    filter_block::<T, 4>(&before.lines, before.stride, from, rows, s);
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
