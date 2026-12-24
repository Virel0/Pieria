//! CDEF (7.15): each 8x8 block's direction found from its luma, and its samples filtered
//! along that direction and across it, by the strengths its 64x64 block chose.
//!
//! The frame is filtered in place, a line of 8x8 blocks after another. The filter reads the
//! frame as it was before CDEF, two samples past a block each way, so each block is copied
//! with those around it before it is filtered ([`Window`]). By then the block before it has
//! changed, which leaves its last two columns in its own window, and the line above, whose
//! last two rows are kept before it is filtered.

use pieria_av1_tables::{CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR};
use pieria_core::{Error, Limits};

use crate::frame::{FrameCtx, Mi};
use crate::picture::{Either, Picture};
use crate::plane::{Cell, Grid, Plane, Sample};
use crate::simd::cdef::{
    ABSENT, Block, REACH, ROWS, SIDE, Taps, Window, costs, filter, filter_bytes,
};
use crate::tools::{Tool, Tools};
use crate::util::{at, floor_log2};

/// The CDEF direction process: `yDir` and `var` of the 8x8 luma block at (`x0`, `y0`).
pub(crate) fn direction<T: Sample>(
    luma: &Plane<T>,
    x0: usize,
    y0: usize,
    depth: u32,
) -> (usize, i32) {
    let mut samples = [[T::default(); 8]; 8];
    let lines = luma
        .from(x0, y0)
        .map(|(lines, stride)| lines.chunks(stride));
    for (to, line) in samples.iter_mut().zip(lines.into_iter().flatten()) {
        // A plane is held out to a multiple of 64 samples, so all eight are there.
        if let Some(line) = line.first_chunk() {
            *to = *line;
        }
    }
    let mut rows = [[0i16; 8]; 8];
    let all = rows.as_flattened_mut().iter_mut();
    for (to, &s) in all.zip(samples.as_flattened()) {
        *to = (Into::<u16>::into(s) >> (depth - 8)) as i16 - 128;
    }
    let cost = costs(&rows);
    // The first of the largest, without a branch, which no processor could foretell.
    let ranked = (0..8).rev().zip(&cost);
    let best = ranked.fold(0, |best, (i, &c)| best.max(i64::from(c) << 3 | i));
    let (dir, best) = (7 - (best & 7) as usize, (best >> 3) as i32);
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

/// The taps of the strengths `s`, whose places are those of a [`Window`].
fn taps(s: Strengths) -> (Taps<1>, Taps<2>) {
    let parity = ((s.pri >> s.up) & 1) as usize;
    // How far the two samples along direction `dir` lie from the one filtered.
    let steps = |dir: usize| {
        [0, 1].map(|k| {
            let entry = |i: usize| isize::from(at(&CDEF_DIRECTIONS, ((dir & 7) * 2 + k) * 2 + i));
            entry(0) * SIDE as isize + entry(1)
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
    (pri, sec)
}

/// Runs `$filter::<W, PRI, SEC>` for a block `$w` samples wide by the strengths `$s`, not both
/// 0.
macro_rules! by_kind {
    ($filter:ident, $w:expr, $s:expr, $($arg:expr),*) => {
        match ($w, $s.pri != 0, $s.sec != 0) {
            (8, true, true) => $filter::<8, true, true>($($arg),*),
            (8, true, false) => $filter::<8, true, false>($($arg),*),
            (8, false, _) => $filter::<8, false, true>($($arg),*),
            (_, true, true) => $filter::<4, true, true>($($arg),*),
            (_, true, false) => $filter::<4, true, false>($($arg),*),
            _ => $filter::<4, false, true>($($arg),*),
        }
    };
}

/// Writes the first `w` numbers, 4 or 8, of each row of `out` to the row of `to`.
#[inline(always)]
fn put_rows<'a, T: Sample, V: Copy>(
    to: impl Iterator<Item = &'a mut [T]>,
    out: &[[V; 8]; 8],
    w: usize,
    sample: impl Fn(V) -> T,
) {
    for (to, out) in to.zip(out) {
        if w == 8 {
            if let Some(to) = to.first_chunk_mut::<8>() {
                *to = out.map(&sample);
            }
        } else if let (Some(to), Some(out)) = (to.first_chunk_mut::<4>(), out.first_chunk::<4>()) {
            *to = out.map(&sample);
        }
    }
}

/// The lines of 8x8 blocks of 64 rows. The frame's rows are filtered in steps that end a line
/// before a multiple of them (`decoder/filters.rs`).
pub(crate) const LINES: usize = 8;

/// A plane while a line of its blocks is filtered.
struct Filtering<'a, T: Copy> {
    plane: &'a mut Plane<T>,
    /// The two rows above the line, before CDEF, if they aren't in the plane.
    above: Option<&'a [T]>,
    /// How many of its samples, across and down, are in the frame's blocks.
    size: [usize; 2],
    /// A block's width and height, and the line's first row.
    block: [usize; 2],
    y: usize,
    window: Window<T>,
    /// Where the block in the window starts, if there is one.
    held: Option<usize>,
}

impl<T: Sample> Filtering<'_, T> {
    /// Copies the block at `x`, and [`REACH`] samples each way, into the window.
    #[inline(always)]
    fn load(&mut self, x: usize) {
        let [w, _] = self.block;
        // The block before this one, if it was filtered, has the samples to the left as they
        // were.
        let kept = self.held.is_some_and(|held| held + w == x);
        self.held = Some(x);
        self.load_inside(x, kept)
            .unwrap_or_else(|| self.load_any(x, kept));
    }

    /// [`Filtering::load`] for a block whose window lies in the plane.
    #[inline(always)]
    fn load_inside(&mut self, x: usize, kept: bool) -> Option<()> {
        let [w, h] = self.block;
        let (x, y) = (x.checked_sub(REACH)?, self.y.checked_sub(REACH)?);
        let (lines, stride) = self.plane.from(x, y)?;
        // All of it, before the window changes, and whole rows of the window in each line.
        let lines = lines.get(..(h + 2 * REACH - 1) * stride + SIDE)?;
        if stride < SIDE {
            return None;
        }
        if let Some(above) = self.above {
            above.get(..self.size[0] + x + SIDE)?;
        }
        let (above, inside) = self.window.split_first_chunk_mut::<REACH>()?;
        for (i, to) in above.iter_mut().enumerate() {
            let row = match self.above {
                Some(above) => above.get(i * self.size[0] + x..)?,
                None => lines.get(i * stride..)?,
            };
            *to = *row.first_chunk()?;
        }
        let (own, below) = inside.split_at_mut_checked(h)?;
        let (lines, after) = lines.get(REACH * stride..)?.split_at_checked(h * stride)?;
        if kept {
            T::carry(own, w, lines, stride);
        } else {
            for (to, row) in own.iter_mut().zip(lines.chunks(stride)) {
                *to = *row.first_chunk()?;
            }
        }
        for (to, row) in below.iter_mut().take(REACH).zip(after.chunks(stride)) {
            *to = *row.first_chunk()?;
        }
        Some(())
    }

    /// [`Filtering::load`] for any block.
    #[cold]
    fn load_any(&mut self, x: usize, kept: bool) {
        let [w, h] = self.block;
        for (i, to) in self.window.iter_mut().enumerate().take(h + 2 * REACH) {
            let left = [at(to, w), at(to, w + 1)];
            // Nothing is before the frame's first column.
            let (from, to) = match x.checked_sub(REACH) {
                Some(from) => (from, &mut to[..]),
                None => (x, to.get_mut(REACH..).unwrap_or_default()),
            };
            let above = self.above.filter(|_| i < REACH);
            if let Some(above) = above {
                let row = above.get(i * self.size[0] + from..).unwrap_or_default();
                to.iter_mut().zip(row).for_each(|(to, &s)| *to = s);
                continue;
            }
            let Some(y) = (self.y + i).checked_sub(REACH) else {
                continue;
            };
            let row = self.plane.row(from, y, SIDE);
            if let (Some(to), Some(row)) = (to.first_chunk_mut(), row.first_chunk::<SIDE>()) {
                *to = *row;
            } else {
                to.iter_mut().zip(row).for_each(|(to, &s)| *to = s);
            }
            if kept && (REACH..REACH + h).contains(&i) {
                to.iter_mut().zip(left).for_each(|(to, s)| *to = s);
            }
        }
    }

    /// Filters the block at `x` by the strengths `s`, not both 0, whose taps are `pri` and
    /// `sec`.
    fn block(&mut self, x: usize, s: Strengths, (pri, sec): &(Taps<1>, Taps<2>)) {
        self.load(x);
        let ([w, h], [width, height], y) = (self.block, self.size, self.y);
        let inside = [x > 0, x + w < width, y > 0, y + h < height];
        let whole = inside == [true; 4];
        let to = self.plane.rows_mut(x, y, w, h);
        let window = T::window(&self.window);
        if let (Either::Bytes(window), true) = (window, whole) {
            let mut out = [[0; 8]; 8];
            by_kind!(filter_bytes, w, s, window, h, pri, sec, &mut out);
            return put_rows(to, &out, w, |v: u8| T::narrow(v.into()));
        }
        let mut lines;
        let window = if let (Either::Words(window), true) = (window, whole) {
            window
        } else {
            // The samples past the frame's blocks are absent.
            lines = [[ABSENT; SIDE]; ROWS];
            let [left, right, up, down] = inside.map(|inside| if inside { REACH } else { 0 });
            let rows = lines.iter_mut().zip(&self.window).take(REACH + h + down);
            for (to, from) in rows.skip(REACH - up) {
                let to = to.iter_mut().zip(from).take(REACH + w + right);
                to.skip(REACH - left).for_each(|(to, &s)| *to = s.into());
            }
            &lines
        };
        let block = Block {
            lines: window.as_flattened(),
            stride: SIDE,
            from: REACH * SIDE + REACH,
            height: h,
        };
        let mut out = [[0; 8]; 8];
        by_kind!(filter, w, s, &block, pri, sec, &mut out);
        put_rows(to, &out, w, |v: u16| T::narrow(v as i16));
    }
}

/// What CDEF keeps from one line of blocks to the next.
#[derive(Debug, Default)]
pub(crate) struct Cdef<T> {
    /// Of each plane, the last two rows of the line kept, before CDEF, and room for those of
    /// the next.
    kept: [[Vec<T>; 2]; 3],
    /// The line kept, if any.
    line: Option<usize>,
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

impl<T: Sample> Cdef<T> {
    /// What CDEF needs for the frame `f` describes.
    pub(crate) fn new(f: &FrameCtx<'_>, limits: &Limits) -> Result<Self, Error> {
        let mut cdef = Self::default();
        for (plane, kept) in cdef.kept.iter_mut().enumerate().take(f.num_planes) {
            let len = REACH * ((f.mi_cols * 4) >> f.sub(plane).0);
            limits.allocation((len * size_of::<T>()) as u64, 0)?;
            *kept = [vec![T::default(); len], vec![T::default(); len]];
        }
        Ok(cdef)
    }

    /// The CDEF process for line `line` of 8x8 blocks: those whose 64x64 block read a
    /// `cdef_idx` are filtered in `picture`. The lines of a frame come in order.
    pub(crate) fn line(
        &mut self,
        f: &FrameCtx<'_>,
        mi: &Grid<Mi>,
        cdef_idx: &Grid<i8>,
        picture: &mut Picture<T>,
        line: usize,
        tools: &mut Tools,
    ) {
        let r = line * 2;
        let pairs = mi.row(r).chunks(2).zip(mi.row(r + 1).chunks(2));
        let filtered = |(i, (above, below)): (usize, (&[Cell], &[Cell]))| {
            let idx = usize::try_from(cdef_idx.get(i / 8, r / 16)).ok()?;
            let skipped = above
                .iter()
                .chain(below)
                .all(|cell| mi.kept().get(cell).skip);
            (!skipped).then_some((i * 2, idx))
        };
        let blocks = pairs.enumerate().take(f.mi_cols.div_ceil(2));
        let mut blocks = blocks.filter_map(filtered).peekable();
        // The last line of a step is kept even so: loop restoration changes its rows in place
        // before the next line reads the two last of them.
        if blocks.peek().is_none() && line % LINES != LINES - 2 {
            return;
        }
        // The rows above: if that line wasn't kept, it wasn't filtered and they are in the
        // plane still.
        let kept = line > 0 && self.line == Some(line - 1);
        self.line = Some(line);
        let mut planes = [None, None, None];
        let all = picture.planes.iter_mut().zip(&mut self.kept);
        for (i, ((plane, [above, last]), slot)) in all.zip(&mut planes).enumerate() {
            if i >= f.num_planes {
                break;
            }
            let (sub_x, sub_y) = f.sub(i);
            let ([w, h], width) = ([8 >> sub_x, 8 >> sub_y], (f.mi_cols * 4) >> sub_x);
            let y = line * h;
            for (i, to) in last.chunks_exact_mut(width.max(1)).enumerate() {
                let row = plane.row(0, y + h - REACH + i, width);
                to.iter_mut().zip(row).for_each(|(to, &s)| *to = s);
            }
            *slot = Some(Filtering {
                plane,
                above: kept.then_some(&above[..]),
                size: [width, (f.mi_rows * 4) >> sub_y],
                block: [w, h],
                y,
                window: [[T::default(); SIDE]; ROWS],
                held: None,
            });
        }
        for (c, idx) in blocks {
            tools.hit(Tool::Cdef);
            let [Some(luma), ..] = &planes else { break };
            let [luma, chroma] = strengths(f, luma.plane, [r, c], idx);
            let (y, uv) = planes.split_at_mut(1);
            for (i, (s, planes)) in [(luma, y), (chroma, uv)].into_iter().enumerate() {
                if s.pri != 0 || s.sec != 0 {
                    let taps = taps(s);
                    for plane in planes.iter_mut().flatten() {
                        plane.block((c * 4) >> f.sub(i).0, s, &taps);
                    }
                }
            }
        }
        for [above, last] in &mut self.kept {
            std::mem::swap(above, last);
        }
    }
}

#[cfg(test)]
use by_the_book::constrain;

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
