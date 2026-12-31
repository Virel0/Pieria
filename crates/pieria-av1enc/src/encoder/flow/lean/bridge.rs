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

/// How many 4 × 4 luma rows past a superblock row are deblocked with it.
const PAST: usize = 2;

/// The filters of a frame, by superblock rows filtered in any order: `super::super::filter`'s,
/// from and into planes of the samples' own size.
/// A window a row is deblocked in, and room for its samples in their own size.
pub(crate) type Window<T> = (Plane, Vec<T>);

pub(super) struct Filtering<'a, T> {
    area: Area,
    lf: LoopFilter,
    /// CDEF's strengths and the blocks' sets, if the frame uses it: luma's alone.
    cdef: Option<&'a (Cdef, Choices)>,
    /// Windows no thread is using: one a row is deblocked in, and room for its samples in
    /// their own size, which CDEF reads.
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

    /// The part of the frame whose blocks row `k`'s filters read.
    pub(super) fn reads(&self, k: usize) -> TileRect {
        TileRect {
            row_start: (k * SB4).saturating_sub(PAST),
            row_end: ((k + 1) * SB4 + PAST).min(self.area.mi_rows),
            col_start: 0,
            col_end: self.area.mi_cols,
        }
    }

    /// Filters row `k` of `frame` once: it and the rows beside it hold their last samples
    /// before the filters, and `grid` their blocks ([`Self::reads`]).
    pub(super) fn filter(&self, k: usize, grid: &Grid, frame: &[Strip<'_, T>]) -> Option<()> {
        let mut windows = self.windows.lock().ok()?.pop().unwrap_or_default();
        for plane in 0..3 {
            self.plane((plane, k), grid, frame, &mut windows)?;
        }
        self.windows.lock().ok()?.push(windows);
        Some(())
    }

    /// The samples of `rows` of `plane` that `strip` holds, from before the filters, into
    /// `window`.
    fn unfiltered(
        strip: &Strip<'_, T>,
        plane: usize,
        window: &mut Plane,
        rows: Range<usize>,
    ) -> Option<()> {
        let edges = strip.edges.get(plane)?;
        let across = (0, window.width());
        if edges.get().is_none() {
            let bands = strip.bands.read().ok()?;
            // Whoever filters the strip sets `edges` before it asks to write its bands,
            // which it can't while this reads: with none there, the samples are the old ones.
            if edges.get().is_none() {
                widen(bands.get(plane)?, window, across, rows);
                return Some(());
            }
        }
        for edge in edges.get()? {
            for y in rows.clone() {
                let line = edge.row(0, y, across.1);
                window.row_mut(0, y, line.len()).copy_from_slice(line);
            }
        }
        Some(())
    }

    /// Filters superblock row `k` of `plane`, working in `windows`.
    fn plane(
        &self,
        (plane, k): (usize, usize),
        grid: &Grid,
        frame: &[Strip<'_, T>],
        (window, room): &mut Window<T>,
    ) -> Option<()> {
        let (area, lf) = (self.area, self.lf);
        let (first, sub) = (k * SB4, plane.min(1));
        let samples = |rows: Range<usize>| (rows.start * 4) >> sub..(rows.end * 4) >> sub;
        // To the end of the superblocks, which may lie past the frame's last block row.
        let (top, end) = (first.saturating_sub(PAST), first + SB4);
        let tall = 64 >> sub;
        let rows = samples(top..end + PAST);
        let rows = rows.start..rows.end.min(frame.len() * tall);
        let across = (area.mi_cols.div_ceil(SB4) * 64) >> sub;
        window.reset(rows.start, across, rows.len());
        let beside = frame.iter().enumerate().take(k + 2);
        for (j, strip) in beside.skip(k.saturating_sub(1)) {
            let held = (j * tall).max(rows.start)..((j + 1) * tall).min(rows.end);
            Self::unfiltered(strip, plane, window, held)?;
        }
        let strip = frame.get(k)?;
        let edge = |rows| window.part(samples(rows));
        // Set once: a row is filtered once.
        let _ = strip
            .edges
            .get(plane)?
            .set([edge(first..first + PAST), edge(end - PAST..end)]);
        if lf.level[0] != 0 || lf.level[1] != 0 {
            let all = 0..area.mi_cols;
            let rows = top..(end + PAST).min(area.mi_rows);
            filter_part(window, plane, 0, grid, area, lf, (rows, all.clone()));
            // The horizontal edges from the row's top to its bottom, both among them.
            let rows = first..(end + 1).min(area.mi_rows);
            filter_part(window, plane, 1, grid, area, lf, (rows, all));
        }
        let own = samples(first..end);
        let mut bands = strip.bands.write().ok()?;
        let band = bands.get_mut(plane)?;
        let (Some((cdef, choices)), 0) = (self.cdef, plane) else {
            narrow(window, band, (0, across), own);
            return Some(());
        };
        // The row's samples as they are deblocked, then its blocks as CDEF makes them.
        let (wide, stride, top) = window.rows_from();
        let input = Deblocked {
            rows: (T::held(wide, room), stride),
            top,
        };
        for y in own {
            let line = input.from(0, y).get(..across)?;
            band.rest_mut(0, y as i64)
                .get_mut(..across)?
                .copy_from_slice(line);
        }
        filter_row(&input, band, first, grid, area, (cdef, choices));
        Some(())
    }
}
