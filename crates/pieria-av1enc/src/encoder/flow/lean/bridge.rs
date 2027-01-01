//! The jobs of a frame that still work in samples of 16 bits, whatever the planes hold:
//! the blocks tried again as intra blocks, and the in-loop filters. Each copies the part
//! of the frame it works on out of the planes and what it made back into them.

use std::ops::Range;
use std::sync::Mutex;

use super::{Hand, Strip};
use crate::cdef::{Cdef, Choices};
use crate::deblock::{Area, LoopFilter, filter_part};
use crate::encoder::flow::again::{Passed, Passing, keep, wait};
use crate::frame::{Grid, ROWS_ABOVE, SB4, TileRect};
use crate::lean::Sample;
use crate::lean::cdef::{Deblocked, filter_row};
use crate::lean::planes::Band;
use crate::plane::{Plane, Rows};
use crate::search::Search;
use crate::tools::Filters;

/// Copies into `window` the samples of its columns from `x` on, `w` of them, that `band`
/// holds of `rows`.
#[inline(always)]
fn widen<T: Sample>(
    band: &Band<'_, T>,
    window: &mut Plane,
    (x, w): (usize, usize),
    rows: Range<usize>,
) {
    for y in rows {
        let line = band.from(x as i64, y as i64);
        let into = window.row_mut(x, y, w);
        for (d, &s) in into.iter_mut().zip(line) {
            *d = s.into();
        }
    }
}

/// Copies the samples of `window`'s columns from `x` on, `w` of them, in `rows` into
/// `band`, which holds those rows.
#[inline(always)]
fn narrow<T: Sample>(
    window: &Plane,
    band: &mut Band<'_, T>,
    (x, w): (usize, usize),
    rows: Range<usize>,
) {
    for y in rows {
        let line = window.row(x, y, w);
        let into = band.rest_mut(x as i64, y as i64);
        for (d, &s) in into.iter_mut().zip(line) {
            *d = T::of(s);
        }
    }
}

impl<T: Sample> Hand<'_, T> {
    /// Tries again the blocks of tile `t`'s row `k` that the search asked for, and says how
    /// far it is to the row after.
    pub(super) fn again(&self, t: usize, k: usize) -> Option<()> {
        let (tile, r) = self.top(t, k)?;
        let rows = self.passed.get(t)?;
        let mut row = Passing {
            row: rows.get(k)?,
            finished: false,
        };
        let columns = (tile.col_start..tile.col_end).step_by(SB4);
        let mut busy = false;
        for c in columns.clone() {
            let cell = self.cell(r, c)?.read().ok()?;
            busy |= !cell.as_ref()?.again.is_empty();
        }
        if busy {
            let before = k.checked_sub(1).and_then(|k| rows.get(k));
            self.again_row(tile, r, before, &row)?;
        }
        row.reach(columns.len());
        row.finished = true;
        Some(())
    }

    /// [`Hand::again`] for the row at 4 × 4 block row `r` of `tile`, which has blocks to
    /// try, `before` being how far the row before is, if there is one.
    fn again_row(
        &self,
        tile: TileRect,
        r: usize,
        before: Option<&Passed>,
        row: &Passing<'_>,
    ) -> Option<()> {
        let lean = self.lean;
        let strip = self.recon.get(r / SB4)?;
        let columns: Vec<usize> = (tile.col_start..tile.col_end).step_by(SB4).collect();
        let mut state = lean.frame.band(tile, r);
        let source = lean.picture.row(tile, r);
        state.source = &source;
        for (plane, window) in state.recon.iter_mut().enumerate() {
            let sub = plane.min(1);
            let (x, top) = ((tile.col_start * 4) >> sub, (r * 4) >> sub);
            let bands = strip.bands.read().ok()?;
            let across = (x, window.width());
            widen(bands.get(plane)?, window, across, top..top + (64 >> sub));
        }
        for &c in &columns {
            let cell = self.cell(r, c)?.read().ok()?;
            state.grid.merge(&cell.as_ref()?.grid, r);
        }
        let mut search =
            Search::new(state, lean.forward, lean.coefficients, None).with_effort(lean.effort);
        let mut kept = Vec::new();
        let mut taken = 0;
        for (j, &c) in columns.iter().enumerate() {
            let cell = self.cell(r, c)?;
            let held = cell.read().ok()?;
            let super::Cell { node, again, .. } = held.as_ref()?;
            if again.is_empty() {
                drop(held);
                row.reach(j + 1);
                continue;
            }
            let needed = (j + 2).min(columns.len());
            if let Some(before) = before.filter(|_| taken < needed) {
                let ready = wait(before, needed)?.0;
                self.take(&mut search, r, columns.get(taken..ready)?)?;
                taken = ready;
            }
            search.retry_superblock((r, c), node.as_ref()?, again, &mut kept);
            drop(held);
            if !kept.is_empty() {
                let state = search.state_mut();
                let mut bands = strip.bands.write().ok()?;
                for (plane, (window, band)) in state.recon.iter().zip(bands.iter_mut()).enumerate()
                {
                    let sub = plane.min(1);
                    let (across, top) = (((c * 4) >> sub, 64 >> sub), (r * 4) >> sub);
                    narrow(window, band, across, top..top + (64 >> sub));
                }
                drop(bands);
                keep(cell, &mut kept, (r, c))?;
            }
            row.reach(j + 1);
        }
        Some(())
    }

    /// Copies into the band `search` works in what the superblocks at the 4 × 4 block
    /// columns `columns` of the row above it, which starts at 4 × 4 block row `r`, leave it
    /// to read: their last row of samples and last [`ROWS_ABOVE`] rows of blocks.
    fn take(&self, search: &mut Search<'_>, r: usize, columns: &[usize]) -> Option<()> {
        let state = search.state_mut();
        let bands = self.recon.get(r / SB4 - 1)?.bands.read().ok()?;
        for (plane, band) in bands.iter().enumerate() {
            let sub = plane.min(1);
            let y = ((r * 4) >> sub) - 1;
            for &c in columns {
                let across = ((c * 4) >> sub, 64 >> sub);
                widen(band, state.recon.get_mut(plane)?, across, y..y + 1);
            }
        }
        drop(bands);
        for &c in columns {
            let above = self.cell(r - SB4, c)?.read().ok()?;
            state.grid.merge(&above.as_ref()?.grid, r - ROWS_ABOVE);
        }
        Some(())
    }
}

/// How many 4 × 4 luma rows and columns past its own a part of a superblock row is
/// deblocked with.
const PAST: usize = 2;

/// How many superblocks a part of a row holds at least, and the most parts a row is
/// filtered in.
const SUPERBLOCKS: usize = 6;
const PARTS: usize = 4;

/// A window a part of a row is deblocked in, and room for its samples in their own size
/// and for the blocks CDEF makes of them.
pub(crate) type Window<T> = (Plane, Vec<T>, Vec<T>);

/// A superblock row of a plane before the filters, as much as its other parts and the
/// rows beside it read: its first and last rows, and the columns either side of where two
/// of its parts meet.
pub(super) struct Unfiltered {
    ends: [Plane; 2],
    sides: Vec<Plane>,
}

/// The filters of a frame, by parts of superblock rows filtered in any order:
/// `super::super::filter`'s, from and into planes of the samples' own size, each row in up
/// to [`PARTS`] parts of its columns, so that a frame's last rows are shared among the
/// threads. A part is deblocked in a window copied from the frame with [`PAST`] 4 × 4
/// columns more either side, as a row is with as many rows above and below: of the
/// vertical edges further out, the nearest lies 8 luma samples from the part, where only
/// blocks of 8 × 8 have one, and changes 3 samples each side of it, none of which the
/// part's own edges or its CDEF read.
pub(super) struct Filtering<'a, T> {
    area: Area,
    lf: LoopFilter,
    /// CDEF's strengths and the blocks' sets, if the frame uses it: luma's alone.
    cdef: Option<&'a (Cdef, Choices)>,
    /// Windows no thread is using.
    windows: &'a Mutex<Vec<Window<T>>>,
}

impl<'a, T: Sample> Filtering<'a, T> {
    /// The deblocking filter and CDEF of `filters` for a frame of `area`, working in
    /// `windows`; none if it has neither.
    pub(super) fn new(
        area: Area,
        filters: &'a Filters,
        windows: &'a Mutex<Vec<Window<T>>>,
    ) -> Option<Self> {
        filters.any().then_some(Self {
            area,
            lf: filters.lf,
            cdef: filters.cdef.as_ref(),
            windows,
        })
    }

    /// How many parts a row is filtered in.
    pub(super) fn parts(&self) -> usize {
        let across = self.area.mi_cols.div_ceil(SB4);
        (across / SUPERBLOCKS).clamp(1, PARTS)
    }

    /// The superblock columns of a row's part numbered `part`.
    fn columns(&self, part: usize) -> Range<usize> {
        let (across, parts) = (self.area.mi_cols.div_ceil(SB4), self.parts());
        part * across / parts..(part + 1) * across / parts
    }

    /// The part of the frame whose blocks the filters of row `k`'s part `part` read.
    pub(super) fn reads(&self, k: usize, part: usize) -> TileRect {
        let columns = self.columns(part);
        TileRect {
            row_start: (k * SB4).saturating_sub(PAST),
            row_end: ((k + 1) * SB4 + PAST).min(self.area.mi_rows),
            col_start: (columns.start * SB4).saturating_sub(PAST),
            col_end: (columns.end * SB4 + PAST).min(self.area.mi_cols),
        }
    }

    /// Filters the part numbered `part` of row `k` of `frame` once: the row and those
    /// beside it hold their last samples before the filters, and `grid` their blocks
    /// ([`Self::reads`]).
    pub(super) fn filter(
        &self,
        (k, part): (usize, usize),
        grid: &Grid,
        frame: &[Strip<'_, T>],
    ) -> Option<()> {
        let mut window = self.windows.lock().ok()?.pop().unwrap_or_default();
        for plane in 0..3 {
            self.plane((plane, k, part), grid, frame, &mut window)?;
        }
        self.windows.lock().ok()?.push(window);
        Some(())
    }

    /// What the other parts of superblock row `k` of `plane` and the rows beside it read
    /// of it from before the filters, kept from before its first part is filtered.
    fn kept<'s>(&self, strip: &'s Strip<'_, T>, plane: usize, k: usize) -> Option<&'s Unfiltered> {
        let edges = strip.edges.get(plane)?;
        if let Some(kept) = edges.get() {
            return Some(kept);
        }
        let sub = plane.min(1);
        let (tall, past) = (64 >> sub, (PAST * 4) >> sub);
        let across = (self.area.mi_cols.div_ceil(SB4) * 64) >> sub;
        let top = k * tall;
        let bands = strip.bands.read().ok()?;
        let band = bands.get(plane)?;
        let cut = |(x, y): (usize, usize), (w, h): (usize, usize)| {
            let mut plane = Plane::window(x, y, w, h);
            widen(band, &mut plane, (x, w), y..y + h);
            plane
        };
        let ends = [(0, top), (0, top + tall - past)].map(|at| cut(at, (across, past)));
        let meets = (1..self.parts()).map(|part| (self.columns(part).start * 64) >> sub);
        let sides = meets
            .map(|x| cut((x - past, top), (2 * past, tall)))
            .collect();
        drop(bands);
        // No part of the row puts its samples into the frame before this is set, by its
        // own job or another's, so whichever was made first holds the samples from before.
        let _ = edges.set(Unfiltered { ends, sides });
        edges.get()
    }

    /// The samples of `rows` and of the columns `across` of `plane` that the strip beside
    /// the one in hand holds, from before the filters, into `window`.
    fn beside(
        strip: &Strip<'_, T>,
        plane: usize,
        window: &mut Plane,
        (rows, across): (Range<usize>, (usize, usize)),
    ) -> Option<()> {
        let edges = strip.edges.get(plane)?;
        if edges.get().is_none() {
            let bands = strip.bands.read().ok()?;
            // Whoever filters a part of the strip sets `edges` before it asks to write its
            // bands, which it can't while this reads: with none there, the samples are
            // the old ones.
            if edges.get().is_none() {
                widen(bands.get(plane)?, window, across, rows);
                return Some(());
            }
        }
        for end in &edges.get()?.ends {
            copy(end, window, across, rows.clone());
        }
        Some(())
    }

    /// Deblocks the part numbered `part` of superblock row `k` of `plane` in a window, a
    /// copy of it and of what its edges read around it, then puts its samples into the
    /// frame: luma's as CDEF makes them, if the frame has it.
    fn plane(
        &self,
        at: (usize, usize, usize),
        grid: &Grid,
        frame: &[Strip<'_, T>],
        window: &mut Window<T>,
    ) -> Option<()> {
        crate::simd::wider(
            #[inline(always)]
            || self.plane_plain(at, grid, frame, window),
        )
    }

    /// [`Self::plane`], to be compiled for the instructions of its caller.
    #[inline(always)]
    fn plane_plain(
        &self,
        (plane, k, part): (usize, usize, usize),
        grid: &Grid,
        frame: &[Strip<'_, T>],
        (window, room, made): &mut Window<T>,
    ) -> Option<()> {
        let (area, lf) = (self.area, self.lf);
        let (first, sub) = (k * SB4, plane.min(1));
        let samples = |rows: Range<usize>| (rows.start * 4) >> sub..(rows.end * 4) >> sub;
        // To the end of the superblocks, which may lie past the frame's last block row.
        let (top, end) = (first.saturating_sub(PAST), first + SB4);
        let (tall, past) = (64 >> sub, (PAST * 4) >> sub);
        let rows = samples(top..end + PAST);
        let rows = rows.start..rows.end.min(frame.len() * tall);
        let across = (area.mi_cols.div_ceil(SB4) * 64) >> sub;
        let columns = self.columns(part);
        // The part's own columns, and those with the ones its edges read.
        let own = (columns.start * 64) >> sub..(columns.end * 64) >> sub;
        let held = own.start.saturating_sub(past)..(own.end + past).min(across);
        window.reset((held.start, rows.start), held.len(), rows.len());
        let strip = frame.get(k)?;
        let kept = self.kept(strip, plane, k)?;
        let beside = frame.iter().enumerate().take(k + 2);
        for (j, other) in beside.skip(k.saturating_sub(1)) {
            let rows = (j * tall).max(rows.start)..((j + 1) * tall).min(rows.end);
            if j != k {
                Self::beside(other, plane, window, (rows, (held.start, held.len())))?;
                continue;
            }
            // Its own columns as the frame holds them, no part having changed them, and
            // those beside them from before any part did.
            let bands = strip.bands.read().ok()?;
            widen(
                bands.get(plane)?,
                window,
                (own.start, own.len()),
                rows.clone(),
            );
            drop(bands);
            let before = part.checked_sub(1).and_then(|side| kept.sides.get(side));
            if let Some(side) = before {
                copy(
                    side,
                    window,
                    (held.start, own.start - held.start),
                    rows.clone(),
                );
            }
            if let Some(side) = kept.sides.get(part) {
                copy(side, window, (own.end, held.end - own.end), rows.clone());
            }
        }
        if lf.level[0] != 0 || lf.level[1] != 0 {
            let (c0, c1) = (columns.start * SB4, (columns.end * SB4).min(area.mi_cols));
            // The vertical edges from the part's first to the one past its last.
            let edges = c0..(c1 + 1).min(area.mi_cols);
            let rows = top..(end + PAST).min(area.mi_rows);
            filter_part(window, plane, 0, grid, area, lf, (rows, edges));
            // The horizontal edges from the row's top to its bottom, both among them, over
            // the part's columns and those beside them that its CDEF reads.
            let all = c0.saturating_sub(PAST)..(c1 + PAST).min(area.mi_cols);
            let rows = first..(end + 1).min(area.mi_rows);
            filter_part(window, plane, 1, grid, area, lf, (rows, all));
        }
        // The last part takes what lies past the frame's last block with it.
        let across = (own.start, own.len());
        let rows = samples(first..end);
        let (Some((cdef, choices)), 0) = (self.cdef, plane) else {
            narrow(
                window,
                strip.bands.write().ok()?.get_mut(plane)?,
                across,
                rows,
            );
            return Some(());
        };
        // The part's samples as they are deblocked, then its blocks as CDEF makes them.
        let (wide, stride, top) = window.rows_from();
        let input = Deblocked {
            rows: (T::held(wide, room), stride),
            top,
            left: held.start,
        };
        made.clear();
        for y in rows.clone() {
            made.extend_from_slice(input.from(own.start, y).get(..own.len())?);
        }
        let at = (first, columns.start * SB4..columns.end * SB4);
        filter_row(&input, at, grid, area, (cdef, choices), |(x, y), block| {
            let from = (y - rows.start) * own.len() + (x - own.start);
            let lines = made
                .get_mut(from..)
                .unwrap_or(&mut [])
                .chunks_mut(own.len());
            for (line, row) in lines.zip(block) {
                if let Some(line) = line.first_chunk_mut::<8>() {
                    *line = *row;
                }
            }
        });
        let mut bands = strip.bands.write().ok()?;
        bands
            .get_mut(plane)?
            .put((own.start, rows.start), (own.len(), rows.len()), made);
        Some(())
    }
}

/// Copies into `window` the samples of the columns from `x` on, `w` of them, of those of
/// `rows` that `from` holds: it holds those columns of each row it holds.
fn copy(from: &Plane, window: &mut Plane, (x, w): (usize, usize), rows: Range<usize>) {
    for y in rows {
        let line = from.row(x, y, w);
        window.row_mut(x, y, line.len()).copy_from_slice(line);
    }
}
