//! The in-loop filters of a frame a superblock row at a time, in the reconstruction's place.
//!
//! CDEF reads the deblocked samples of the row and two rows more above and below it. Those
//! take the deblocking of the vertical edges they cross and of the horizontal edges along
//! the row's top and bottom and inside it, which read at most 7 rows past the edge. No other
//! edge changes them: of the horizontal edges further out, the nearest lies 8 luma rows from
//! the row, where only blocks of 8 × 8 have one, and changes 3 samples each side of it. In
//! chroma all of it is half as large. So the row is deblocked with [`PAST`] luma rows more
//! at its top and bottom, in a window copied from the reconstruction, and no row waits for
//! another to be filtered; the edges in the extra rows are filtered twice, once for each of
//! the two superblock rows they lie by.
//!
//! The filtered row then takes the place of the one before the filters. The rows beside it
//! may still need that one's outermost samples, so those are copied out first ([`Strip`]).

use std::ops::Range;
use std::sync::{Mutex, OnceLock, RwLock};

use crate::cdef::{Cdef, Choices, filter_band};
use crate::deblock::{Area, LoopFilter, filter_part};
use crate::frame::{Grid, SB4, TileRect};
use crate::plane::{Band, Plane};
use crate::tools::Filters;

/// How many 4 × 4 luma rows past a superblock row are deblocked with it.
const PAST: usize = 2;

/// A superblock row of a plane of the reconstruction.
pub(super) struct Strip<'a> {
    /// Its samples: before the in-loop filters until `edges` is there, then perhaps after.
    pub(super) band: RwLock<Band<'a>>,
    /// Its first and last rows before the filters, as many as the rows beside it read, from
    /// when it is about to be filtered.
    edges: OnceLock<[Plane; 2]>,
}

impl<'a> Strip<'a> {
    /// The strip of `band`, not filtered.
    pub(super) fn new(band: Band<'a>) -> Self {
        Self {
            band: RwLock::new(band),
            edges: OnceLock::new(),
        }
    }

    /// Adds to `window` those of `rows` that the strip holds, from before the filters.
    fn unfiltered(&self, window: &mut Plane, rows: &Range<usize>) -> Option<()> {
        if self.edges.get().is_none() {
            let band = self.band.read().ok()?;
            // Whoever filters the strip sets `edges` before it asks to write `band`, which
            // it can't while this reads: with none there, the samples are the old ones.
            if self.edges.get().is_none() {
                window.append(&*band, rows.clone());
                return Some(());
            }
        }
        for edge in self.edges.get()? {
            window.append(edge, rows.clone());
        }
        Some(())
    }
}

/// The filters of a frame, by superblock rows filtered in any order.
pub(super) struct FilterRows<'a> {
    area: Area,
    lf: LoopFilter,
    /// CDEF's strengths and the blocks' sets, if the frame uses it: luma's alone, chroma's
    /// being zero.
    cdef: Option<&'a (Cdef, Choices)>,
    /// Windows no thread is using.
    windows: Mutex<Vec<Plane>>,
}

impl<'a> FilterRows<'a> {
    /// The deblocking filter and CDEF of `filters` for a frame of `area`; none if it has
    /// neither. CDEF's chroma strengths are zero.
    pub(super) fn new(area: Area, filters: &'a Filters) -> Option<Self> {
        filters.any().then(|| Self {
            area,
            lf: filters.lf,
            cdef: filters.cdef.as_ref(),
            windows: Mutex::new(Vec::new()),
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

    /// Filters row `k` of `frame`, the strips of each row's planes, once: it and the rows
    /// beside it hold their last samples before the filters, and `grid` their blocks
    /// ([`Self::reads`]). None if a thread stopped while it held one of them.
    pub(super) fn filter(&self, k: usize, grid: &Grid, frame: &[Vec<Strip<'_>>]) -> Option<()> {
        let mut window = self.windows.lock().ok()?.pop().unwrap_or_default();
        for plane in 0..frame.get(k)?.len() {
            self.plane((plane, k), grid, frame, &mut window)?;
        }
        self.windows.lock().ok()?.push(window);
        Some(())
    }

    /// Filters superblock row `k` of `plane`, working in `window`.
    fn plane(
        &self,
        (plane, k): (usize, usize),
        grid: &Grid,
        frame: &[Vec<Strip<'_>>],
        window: &mut Plane,
    ) -> Option<()> {
        let (area, lf) = (self.area, self.lf);
        let (first, sub) = (k * SB4, plane.min(1));
        let samples = |rows: Range<usize>| (rows.start * 4) >> sub..(rows.end * 4) >> sub;
        // To the end of the superblocks, which may lie past the frame's last block row.
        let (top, end) = (first.saturating_sub(PAST), first + SB4);
        let rows = samples(top..end + PAST);
        // Of its full size at once: there is a window for each thread, and one grown row by
        // row takes up to twice its samples.
        let across = (area.mi_cols.div_ceil(SB4) * 64) >> sub;
        window.start(rows.start, rows.len() * across);
        for row in frame.iter().take(k + 2).skip(k.saturating_sub(1)) {
            row.get(plane)?.unfiltered(window, &rows)?;
        }
        let strip = frame.get(k)?.get(plane)?;
        let edge = |rows| window.part(samples(rows));
        // Set once: a row is filtered once.
        let _ = strip
            .edges
            .set([edge(first..first + PAST), edge(end - PAST..end)]);
        if lf.level[0] != 0 || lf.level[1] != 0 {
            let across = 0..area.mi_cols;
            let rows = top..(end + PAST).min(area.mi_rows);
            filter_part(window, plane, 0, grid, area, lf, (rows, across.clone()));
            // The horizontal edges from the row's top to its bottom, both among them.
            let rows = first..(end + 1).min(area.mi_rows);
            filter_part(window, plane, 1, grid, area, lf, (rows, across));
        }
        let mut band = strip.band.write().ok()?;
        band.copy_from(window);
        if let (0, Some((cdef, choices))) = (plane, self.cdef) {
            let with = (cdef, choices);
            filter_band((window, window), &mut band, 0, first, grid, area, with);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
