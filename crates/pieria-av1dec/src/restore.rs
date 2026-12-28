//! Loop restoration (7.17): each restoration unit's Wiener or self guided filter, over
//! stripes of 64 luma rows, reading the frame after CDEF inside a stripe and the frame before
//! it just outside.
//!
//! The frame is restored in place, a stripe after another and in blocks up to 64 samples
//! wide: a block's samples and the three either side are copied to a window first, those left
//! of it as they were before the block there was restored. The rows just outside a stripe are
//! kept from before CDEF ([`Restoration::keep`]).

use std::array::from_fn;

use pieria_core::{Error, Limits};

mod self_guided;

use self::self_guided::{Sums, self_guided_block};
use crate::frame::FrameCtx;
use crate::picture::Picture;
use crate::plane::{Grid, Plane, Sample};
use crate::simd::rows::{Wiener, seven_taps};
use crate::tile::Bounds;
use crate::tools::{Tool, Tools};
use crate::util::at;

/// Restoration types: `RESTORE_NONE`, `RESTORE_WIENER` and `RESTORE_SGRPROJ`; a frame's
/// plane may also have `RESTORE_SWITCHABLE`, 3, and its units then choose.
pub(crate) const NONE: u8 = 0;
pub(crate) const WIENER: u8 = 1;
pub(crate) const SGRPROJ: u8 = 2;

/// `FILTER_BITS`, and `InterRound0` and `InterRound1` of a single prediction.
const FILTER_BITS: u32 = 7;
const ROUND0: u32 = 3;
const ROUND1: u32 = 11;

/// What a restoration unit read: `LrType`, `LrWiener`, `LrSgrSet` and `LrSgrXqd`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LrUnit {
    pub(crate) kind: u8,
    /// The three coded coefficients of the vertical filter, then of the horizontal one.
    pub(crate) wiener: [[i8; 3]; 2],
    pub(crate) sgr_set: u8,
    pub(crate) sgr_xqd: [i8; 2],
}

/// `count_units_in_frame( unitSize, frameSize )`.
pub(crate) fn count_units(unit_size: usize, frame_size: usize) -> usize {
    ((frame_size + (unit_size >> 1)) / unit_size.max(1)).max(1)
}

/// `SUPERRES_NUM`.
const SUPERRES_NUM: usize = 8;

/// A frame's restoration units, or those a tile of it reads, for each plane.
#[derive(Debug, Default)]
pub(crate) struct LrUnits {
    pub(crate) planes: [Grid<LrUnit>; 3],
}

impl LrUnits {
    /// The units of the frame `f` describes; none for a plane that isn't restored.
    pub(crate) fn new(f: &FrameCtx<'_>, limits: &Limits) -> Result<Self, Error> {
        let mut units = Self::default();
        for (plane, grid) in units.planes.iter_mut().enumerate().take(f.num_planes) {
            if f.restoration_type(plane) != NONE {
                let [cols, rows] = f.restoration_units(plane);
                *grid = Grid::new(cols, rows, limits)?;
            }
        }
        Ok(units)
    }

    /// The units the tile at `at` of the frame `f` describes reads, alone.
    pub(crate) fn of_tile(f: &FrameCtx<'_>, at: Bounds, limits: &Limits) -> Result<Self, Error> {
        let mut units = Self::default();
        for (plane, grid) in units.planes.iter_mut().enumerate().take(f.num_planes) {
            if f.restoration_type(plane) != NONE {
                let [left, top] = f.units_before(plane, [at.col_start, at.row_start]);
                let [right, bottom] = f.units_before(plane, [at.col_end, at.row_end]);
                let [cols, rows] = f.restoration_units(plane);
                // The last superblocks of a frame reach past its last blocks.
                let right = if at.col_end < f.mi_cols { right } else { cols };
                let bottom = if at.row_end < f.mi_rows { bottom } else { rows };
                let size = [
                    right.min(cols).saturating_sub(left),
                    bottom.min(rows).saturating_sub(top),
                ];
                *grid = Grid::new(size[0], size[1], limits)?.starting_at(left, top);
            }
        }
        Ok(units)
    }
}

impl FrameCtx<'_> {
    /// How many of the restoration units of plane `plane`, across and down, start before the
    /// 4x4 block at `col` and `row` of the frame: the superblock starting there reads the ones
    /// from there on (`unitColStart` and `unitRowStart` of `read_lr`).
    pub(crate) fn units_before(&self, plane: usize, [col, row]: [usize; 2]) -> [usize; 2] {
        let (sub_x, sub_y) = self.sub(plane);
        let unit = self.restoration_size(plane);
        let size = &self.hdr.size;
        let (numerator, denominator) = if size.use_superres {
            (usize::from(size.superres_denom), SUPERRES_NUM)
        } else {
            (1, 1)
        };
        [
            (col * (4 >> sub_x) * numerator).div_ceil(unit * denominator),
            (row * (4 >> sub_y)).div_ceil(unit),
        ]
    }

    /// `FrameRestorationType[ plane ]`.
    pub(crate) fn restoration_type(&self, plane: usize) -> u8 {
        at(&self.hdr.loop_restoration.frame_restoration_type, plane)
    }

    /// `LoopRestorationSize[ plane ]`.
    pub(crate) fn restoration_size(&self, plane: usize) -> usize {
        usize::from(at(&self.hdr.loop_restoration.loop_restoration_size, plane)).max(1)
    }

    /// The size of plane `plane` once upscaled: `Round2( UpscaledWidth, subX )` and
    /// `Round2( FrameHeight, subY )`.
    pub(crate) fn upscaled_plane_size(&self, plane: usize) -> [usize; 2] {
        let (sub_x, sub_y) = self.sub(plane);
        let size = &self.hdr.size;
        [
            (size.upscaled_width as usize + sub_x) >> sub_x,
            (size.frame_height as usize + sub_y) >> sub_y,
        ]
    }

    /// `unitCols` and `unitRows` of a plane.
    pub(crate) fn restoration_units(&self, plane: usize) -> [usize; 2] {
        let unit = self.restoration_size(plane);
        self.upscaled_plane_size(plane)
            .map(|size| count_units(unit, size))
    }
}

/// How far past a block its filters read, and the widest block restored at once.
const REACH: usize = 3;
const BLOCK: usize = 64;
/// A window's row, and how many rows one has at most: those of a stripe and the ones around.
const STRIDE: usize = BLOCK + 2 * REACH;
const WINDOW_ROWS: usize = 64 + 2 * REACH;

/// A block of up to [`BLOCK`] samples each way being restored, and what the filters work in.
#[derive(Debug)]
pub(crate) struct Work {
    /// The block's samples and the [`REACH`] around it, a row after
    /// another.
    window: Vec<[u16; STRIDE]>,
    w: usize,
    h: usize,
    /// The Wiener filter's rows after its horizontal pass.
    rows: Vec<[i16; BLOCK]>,
    sums: Box<Sums>,
}

impl Default for Work {
    fn default() -> Self {
        Self {
            window: vec![[0; STRIDE]; WINDOW_ROWS],
            w: 0,
            h: 0,
            rows: vec![[0; BLOCK]; WINDOW_ROWS],
            sums: Box::default(),
        }
    }
}

impl Work {
    /// The last samples of each row of the block, which are left of the next one.
    fn last_columns(&self) -> Left {
        let mut left = [[0; REACH]; 64];
        let rows = self.window.iter().skip(REACH);
        for (to, row) in left.iter_mut().zip(rows) {
            if let Some(from) = row.get(self.w..).and_then(|row| row.first_chunk()) {
                *to = *from;
            }
        }
        left
    }

    /// Row `y` of the window, counted from the block's first row less [`REACH`].
    fn window_row(&mut self, y: usize) -> &mut [u16] {
        self.window.get_mut(y).map_or(&mut [], |row| &mut row[..])
    }
}

/// The three samples left of each row of a block.
type Left = [[u16; REACH]; 64];

/// The stripe of a plane being restored: its rows, and what lies either side of them.
struct Stripe<'a> {
    edges: &'a Edges,
    start: usize,
    end: usize,
    /// The plane's size.
    width: usize,
    height: usize,
}

impl Stripe<'_> {
    /// Fills the window of `work` for the block of `w` samples from `x` of the stripe, by the
    /// get source sample process (7.17.6). `left` holds the samples left of the block if
    /// those of `plane` are restored already.
    fn load<T: Sample>(
        &self,
        plane: &Plane<T>,
        [x, w]: [usize; 2],
        left: Option<&Left>,
        work: &mut Work,
    ) {
        (work.w, work.h) = (w, self.end - self.start);
        let first = x.saturating_sub(REACH);
        let missing = REACH - (x - first);
        let len = (x + w + REACH).min(self.width) - first;
        let last_row = self.height - 1;
        for i in 0..work.h + 2 * REACH {
            let y = (self.start + i).saturating_sub(REACH).min(last_row);
            let row = work.window_row(i);
            if y < self.start {
                // The third row above a stripe is the second again, and so below.
                let [above, below] = &self.edges.above;
                let from = if y + 1 == self.start { below } else { above };
                fill(
                    row,
                    missing,
                    from.get(first..first + len).unwrap_or_default(),
                );
            } else if y >= self.end {
                let [_, _, above, below] = &self.edges.end;
                let from = if y == self.end { above } else { below };
                fill(
                    row,
                    missing,
                    from.get(first..first + len).unwrap_or_default(),
                );
            } else {
                fill(row, missing, plane.row(first, y, len));
            }
            if let (Some(left), true) = (left, (self.start..self.end).contains(&y)) {
                let left = at(left, y - self.start);
                row.iter_mut().zip(left).for_each(|(s, v)| *s = v);
            }
        }
    }
}

/// Fills a row of a window with the samples `from`, after `missing` places left of the plane
/// that repeat the first of them; the last is repeated after them.
fn fill<T: Sample>(row: &mut [u16], missing: usize, from: &[T]) {
    let (Some(&before), Some(&after)) = (from.first(), from.last()) else {
        return;
    };
    let (left, rest) = row.split_at_mut(missing.min(row.len()));
    left.fill(before.into());
    let (inside, right) = rest.split_at_mut(from.len().min(rest.len()));
    for (to, &s) in inside.iter_mut().zip(from) {
        *to = s.into();
    }
    right.fill(after.into());
}

/// The Wiener coefficient process (7.17.5) for one direction: the taps from the outer one to
/// the middle one, whose filter is symmetric.
fn wiener_taps(coded: [i8; 3]) -> [i16; 4] {
    let [a, b, c] = coded.map(i16::from);
    [a, b, c, 128 - 2 * (a + b + c)]
}

/// The Wiener filter process (7.17.4) over the block of `work`, into the rows of `to`.
fn wiener_block<'a, T: Sample>(
    work: &mut Work,
    unit: &LrUnit,
    depth: u32,
    to: impl Iterator<Item = &'a mut [T]>,
) {
    let w = work.w;
    let (vertical, horizontal) = (wiener_taps(unit.wiener[0]), wiener_taps(unit.wiener[1]));
    let offset = 1 << (depth + FILTER_BITS - ROUND0 - 1);
    let limit = (1 << (depth + 1 + FILTER_BITS - ROUND0)) - 1;
    let across = Wiener {
        taps: horizontal,
        shift: ROUND0,
        low: -offset as i16,
        high: (limit - offset) as i16,
        bias: 0,
    };
    for (row, window) in work.rows.iter_mut().zip(&work.window).take(work.h + 6) {
        let lines = from_fn(|t| window.get(t..t + BLOCK).unwrap_or_default());
        seven_taps(lines, across, row.get_mut(..w).unwrap_or_default());
    }
    let down = Wiener {
        taps: vertical,
        shift: ROUND1,
        low: 0,
        high: (1 << depth) - 1,
        bias: if depth > 8 { 1 << 14 } else { 0 },
    };
    let mut out = [0; BLOCK];
    for (r, to) in to.enumerate().take(work.h) {
        let lines = from_fn(|t| work.rows.get(r + t).map_or(&[][..], |row| &row[..]));
        seven_taps(lines, down, out.get_mut(..w).unwrap_or_default());
        to.iter_mut()
            .zip(&out)
            .for_each(|(to, &v)| *to = T::narrow(v));
    }
}

/// Rows of a plane as they were before CDEF, at its upscaled width.
#[derive(Debug, Default)]
struct Edges {
    /// The two rows above the stripe being restored.
    above: [Vec<u16>; 2],
    /// The two last rows of the stripe, which are above the next, and the two below it.
    end: [Vec<u16>; 4],
}

/// What a frame's loop restoration keeps from one stripe to the next. A plane's stripes are 64
/// luma rows high and start 8 rows above a multiple of 64.
#[derive(Debug, Default)]
pub(crate) struct Restoration {
    edges: [Edges; 3],
    work: Work,
}

/// Where stripe `number` of a plane ends: the row after its last, which may lie past the
/// plane's.
fn stripe_end(number: usize, sub_y: usize) -> usize {
    (number * 64 + 56) >> sub_y
}

impl Restoration {
    /// What the loop restoration of the frame `f` describes needs.
    pub(crate) fn new(f: &FrameCtx<'_>, limits: &Limits) -> Result<Self, Error> {
        let mut restoration = Self::default();
        for (plane, edges) in restoration.edges.iter_mut().enumerate().take(f.num_planes) {
            if f.restoration_type(plane) == NONE {
                continue;
            }
            let [width, _] = f.upscaled_plane_size(plane);
            limits.allocation(width as u64 * 2, 0)?;
            for row in edges.above.iter_mut().chain(&mut edges.end) {
                row.resize(width, 0);
            }
        }
        Ok(restoration)
    }

    /// Goes on to stripe `number` of each plane restored: keeps the rows either side of its
    /// end. `row( plane, y, to )` gives row `y` of a plane before CDEF, at its upscaled width.
    pub(crate) fn keep(
        &mut self,
        f: &FrameCtx<'_>,
        number: usize,
        mut row: impl FnMut(usize, usize, &mut [u16]),
    ) {
        for (plane, edges) in self.edges.iter_mut().enumerate().take(f.num_planes) {
            if f.restoration_type(plane) == NONE {
                continue;
            }
            let [first, second, ..] = &mut edges.end;
            let [above, below] = &mut edges.above;
            std::mem::swap(above, first);
            std::mem::swap(below, second);
            let (_, sub_y) = f.sub(plane);
            let [_, height] = f.upscaled_plane_size(plane);
            let first = stripe_end(number, sub_y) - 2;
            for (to, y) in edges.end.iter_mut().zip(first..height) {
                row(plane, y, to);
            }
        }
    }

    /// Restores stripe `number` of each plane of `picture`, whose rows hold the upscaled frame
    /// after CDEF; [`Restoration::keep`] went on to it before.
    pub(crate) fn stripe<T: Sample>(
        &mut self,
        f: &FrameCtx<'_>,
        units: &LrUnits,
        picture: &mut Picture<T>,
        number: usize,
        tools: &mut Tools,
    ) {
        for (plane, to) in picture.planes.iter_mut().enumerate().take(f.num_planes) {
            if f.restoration_type(plane) == NONE {
                continue;
            }
            if let (Some(edges), Some(units)) = (self.edges.get(plane), units.planes.get(plane)) {
                restore_stripe(f, units, edges, to, [plane, number], &mut self.work, tools);
            }
        }
    }
}

/// Restores stripe `number` of plane `plane`.
fn restore_stripe<T: Sample>(
    f: &FrameCtx<'_>,
    units: &Grid<LrUnit>,
    edges: &Edges,
    to: &mut Plane<T>,
    [plane, number]: [usize; 2],
    work: &mut Work,
    tools: &mut Tools,
) {
    let (_, sub_y) = f.sub(plane);
    let unit_size = f.restoration_size(plane);
    let [unit_cols, unit_rows] = f.restoration_units(plane);
    let [plane_w, plane_h] = f.upscaled_plane_size(plane);
    let end = stripe_end(number, sub_y).min(plane_h);
    let start = number
        .checked_sub(1)
        .map_or(0, |above| stripe_end(above, sub_y));
    if start >= end {
        return;
    }
    let unit_row = (unit_rows - 1).min((start + (8 >> sub_y)) / unit_size);
    let stripe = Stripe {
        edges,
        start,
        end,
        width: plane_w,
        height: plane_h,
    };
    // The samples left of a block, as they were before the block there was restored.
    let mut left = None;
    let mut unit_before = usize::MAX;
    // Every unit starts at a multiple of the block's width; the last one of a row takes what
    // is left of it.
    for x in (0..plane_w).step_by(BLOCK.min(unit_size)) {
        let unit_col = (unit_cols - 1).min(x / unit_size);
        let unit = units.get(unit_col, unit_row);
        if unit.kind != WIENER && unit.kind != SGRPROJ {
            left = None;
            continue;
        }
        if unit_col != unit_before {
            tools.hit(if unit.kind == WIENER {
                Tool::Wiener
            } else {
                Tool::SelfGuided
            });
            unit_before = unit_col;
        }
        let w = BLOCK.min(unit_size).min(plane_w - x);
        stripe.load(to, [x, w], left.as_ref(), work);
        left = Some(work.last_columns());
        let rows = to.rows_mut(x, start, work.w, work.h);
        if unit.kind == WIENER {
            wiener_block(work, &unit, f.bit_depth, rows);
        } else {
            self_guided_block(work, &unit, f.bit_depth, rows);
        }
    }
}

#[cfg(test)]
use by_the_book::{Area, Source, self_guided, wiener};

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod window_tests;
