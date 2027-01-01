//! An inter frame of [`crate::Preset::LIVE`] coded as a flow in planes of the samples' own
//! size (`crate::lean`): the jobs and their order are the flow's, a superblock is searched
//! in its thread's buffers and put into its row of the frame, and the frame before is read
//! where it lies.

mod bridge;
mod kept;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, RwLock};

use pieria_core::Error;

use super::again::Passed;
use super::jobs::{Batch, Jobs, work};
use super::plan::Plan;
use super::turns::Share;
use super::{Cell, INVALID, Source};
use crate::cdf::Cdfs;
use crate::coarse::{Coarse, Part};
use crate::crew::Crew;
use crate::deblock::Area;
use crate::ec::tokens::Tokens;
use crate::encoder::apart::beside;
use crate::encoder::symbols;
use crate::encoder::tiled::{Coding, Written};
use crate::forward::{Forward, Steps};
use crate::frame::{FrameState, Grid, Mv, ROWS_ABOVE, SB4, TileRect};
use crate::lean::cell::{self, Back, Dims, Moves, Work};
use crate::lean::field::Field;
use crate::lean::planes::Band;
use crate::lean::trial::Tools;
use crate::lean::{Frame, Sample, source};
use crate::preset::Effort;
use crate::quant::Quantizer;
use crate::search::REACH;
pub(crate) use bridge::Window;
use bridge::{Filtering, Unfiltered};
pub(crate) use kept::{Kept, MISSING, Places, Shown, Stored};

/// A superblock row of the reconstruction: its band of every plane.
pub(super) struct Strip<'a, T> {
    /// Its samples: before the in-loop filters until `edges` is there, then perhaps after.
    pub(super) bands: RwLock<[Band<'a, T>; 3]>,
    /// What each plane's other parts and the rows beside it read of it from before the
    /// filters, from when its first part is about to be filtered.
    edges: [OnceLock<Unfiltered>; 3],
    /// Its part of the frame's small copies, made once the row holds its last samples.
    small: Mutex<Part<'a>>,
    /// How many jobs of its filtering are not done.
    left: AtomicUsize,
}

/// What coding a frame this way needs.
pub(super) struct Lean<'a, T> {
    /// The frame's sizes and quantizer.
    pub(super) frame: &'a FrameState,
    /// The picture, as it was handed in and by superblock rows of samples.
    pub(super) picture: Source<'a, T>,
    pub(super) source: source::Source<'a, T>,
    /// The frame before and the small copies of its luma plane.
    pub(super) reference: &'a Frame<T>,
    pub(super) coarse: &'a Coarse,
    /// The frame shown after this one, if it predicts from one.
    pub(super) back: Option<Back<'a, T>>,
    /// Whether the reconstruction is of no use once the frame is coded: no frame predicts
    /// from it and no one asked for it, so the in-loop filters aren't run on it.
    pub(super) bare: bool,
    /// What its blocks may start from.
    pub(super) moves: Moves<'a>,
    /// Whether nothing predicts from the frame, so that what it leaves out is not carried
    /// on.
    pub(super) leaf: bool,
    /// The sum of what the superblocks' searches were left with ([`Work`]'s).
    pub(super) sad: AtomicU64,
    /// The transforms, for the blocks tried again.
    pub(super) forward: &'a Forward,
    pub(super) coefficients: bool,
    pub(super) effort: Effort,
    /// The tiles' writing.
    pub(super) coding: Coding<'a>,
    /// Which threads work, where other frames are coded beside this one.
    pub(super) share: Option<Share<'a>>,
    /// The threads.
    pub(super) crew: &'a Crew,
    /// Buffers for the threads.
    pub(super) works: &'a Mutex<Vec<Work<T>>>,
    /// Windows for the filters.
    pub(super) windows: &'a Mutex<Vec<Window<T>>>,
}

/// A frame in hand: what its jobs leave for each other.
struct Hand<'a, T> {
    lean: &'a Lean<'a, T>,
    tools: Tools<'a>,
    tiles: Vec<symbols::Tile>,
    /// Superblock rows and columns.
    size: (usize, usize),
    /// Each superblock's vector from the coarse search, found by the first thread to ask.
    scouts: Vec<OnceLock<Mv>>,
    /// The same in the frame shown after.
    back_scouts: Vec<OnceLock<Mv>>,
    /// The superblocks searched, by rows.
    cells: Vec<RwLock<Option<Cell>>>,
    /// Each superblock row of the reconstruction.
    recon: Vec<Strip<'a, T>>,
    /// Each tile's rows, tried again.
    passed: Vec<Vec<Passed>>,
    /// The in-loop filters, if the frame has any.
    filters: Option<Filtering<'a, T>>,
    places: Cdfs,
}

impl<T: Sample> Lean<'_, T> {
    /// Codes the frame, its reconstruction with the in-loop filters into `recon`, whose
    /// samples may be anything, and its borders filled, with the small copies of its luma
    /// plane into `small`. Gives the tiles as [`Coding::assemble`] takes them; none if a
    /// thread stopped short. Refused if the picture holds a sample past its bit depth.
    pub(super) fn run(
        &self,
        recon: &mut Frame<T>,
        small: &mut Coarse,
        field: &mut Field,
    ) -> Result<Option<Vec<Written>>, Error> {
        let frame = self.frame;
        let size = (frame.mi_rows.div_ceil(SB4), frame.mi_cols.div_ceil(SB4));
        let tiles = self.coding.tiles();
        let rects: Vec<TileRect> = tiles.iter().map(|tile| tile.rect).collect();
        let lanes = self.coding.lanes(&tiles);
        let filters = Filtering::new(Area::of(frame), self.coding.filters, self.windows);
        // Every row is finished by a job, whether the frame has filters or not.
        let parts = filters.as_ref().map_or(1, Filtering::parts);
        let plan = Plan::new(&rects, lanes, size.0).parts(parts);
        let [luma, chroma] = Quantizer::live(frame.bit_depth, frame.qindex);
        let lambda = crate::search::lambda(&luma) * crate::search::LIVE_LAMBDA;
        let made = |q: Quantizer| (q, Steps::new(|tx| q.rules(tx, lambda)));
        let Some(quick) = self.forward.quicker() else {
            return Ok(None);
        };
        let strip = |(bands, small)| Strip {
            bands: RwLock::new(bands),
            edges: Default::default(),
            small: Mutex::new(small),
            left: AtomicUsize::new(parts),
        };
        let rows = recon.rows_mut().into_iter().zip(small.rows_mut());
        let hand = Hand {
            lean: self,
            tools: Tools {
                quick,
                luma: made(luma),
                chroma: made(chroma),
                lambda,
            },
            size,
            scouts: (0..size.0 * size.1).map(|_| OnceLock::new()).collect(),
            back_scouts: (0..size.0 * size.1).map(|_| OnceLock::new()).collect(),
            cells: (0..size.0 * size.1).map(|_| RwLock::new(None)).collect(),
            recon: rows.map(strip).collect(),
            passed: tiles
                .iter()
                .map(|tile| (0..tile.rows()).map(|_| Passed::default()).collect())
                .collect(),
            tiles,
            filters,
            places: Cdfs::places(),
        };
        let threads = self.coding.threads.min(plan.jobs());
        let shared = (Mutex::new(plan), Condvar::new());
        self.crew.share(threads, &|| {
            // A thread that stopped short has said so in what the threads share.
            let _ = work(&hand, &shared);
        });
        if self.source.invalid() {
            return Err(INVALID);
        }
        field.clear(frame.mi_cols, frame.mi_rows);
        for (at, cell) in hand.cells.iter().enumerate() {
            let (r, c) = (at / size.1 * SB4, at % size.1 * SB4);
            if let Ok(cell) = cell.read()
                && let Some(cell) = cell.as_ref()
            {
                let rows = (r, (r + SB4).min(frame.mi_rows));
                let cols = (c, (c + SB4).min(frame.mi_cols));
                field.take(&cell.grid, rows, cols, self.moves.spans);
            }
        }
        let plan = shared.0.into_inner().ok();
        Ok(plan.and_then(Plan::lanes).and_then(symbols::written))
    }
}

impl<T: Sample> Jobs for Hand<'_, T> {
    fn threads(&self) -> usize {
        self.lean.coding.threads
    }

    fn share(&self) -> Option<Share<'_>> {
        self.lean.share
    }

    fn searches(&self, batch: &Batch) -> Option<()> {
        let kept = self.lean.works.lock().ok()?.pop();
        let mut work = kept.unwrap_or_default();
        for (t, k, c) in batch.iter().flatten().copied() {
            self.search((t, k, c), &mut work)?;
        }
        let sad = std::mem::take(&mut work.sad);
        self.lean.sad.fetch_add(sad, Ordering::Relaxed);
        self.lean.works.lock().ok()?.push(work);
        Some(())
    }

    fn again(&self, t: usize, k: usize) -> Option<()> {
        Hand::again(self, t, k)
    }

    fn find(&self, t: usize, k: usize) -> Option<Tokens> {
        Hand::find(self, t, k)
    }

    fn filter(&self, job: usize) -> Option<()> {
        let parts = self.filters.as_ref().map_or(1, Filtering::parts);
        let (k, part) = (job / parts, job % parts);
        if self.lean.bare {
            return Some(());
        }
        if let Some(filters) = self.filters.as_ref() {
            let grid = self.grid(filters.reads(k, part))?;
            filters.filter((k, part), &grid, &self.recon)?;
        }
        // The job that leaves none of the row's to do finishes it.
        match self.recon.get(k)?.left.fetch_sub(1, Ordering::AcqRel) {
            1 => self.finish(k),
            _ => Some(()),
        }
    }
}

impl<T: Sample> Hand<'_, T> {
    /// The first 4 × 4 block row of tile `t`'s superblock row `k`.
    fn top(&self, t: usize, k: usize) -> Option<(TileRect, usize)> {
        let tile = self.tiles.get(t)?.rect;
        Some((tile, tile.row_start + k * SB4))
    }

    /// The superblock at 4 × 4 block `r`, `c`.
    fn cell(&self, r: usize, c: usize) -> Option<&RwLock<Option<Cell>>> {
        self.cells.get(r / SB4 * self.size.1 + c / SB4)
    }

    /// The coarse search's vector for the superblock at row `i`, column `j` of superblocks.
    fn scout(&self, i: usize, j: usize) -> Option<Mv> {
        self.scout_in(&self.scouts, self.lean.coarse, (i, j))
    }

    /// [`Hand::scout`] in the frame shown after; zero without one.
    fn scout_back(&self, i: usize, j: usize) -> Option<Mv> {
        let back = self.lean.back.as_ref()?;
        self.scout_in(&self.back_scouts, back.coarse, (i, j))
    }

    /// The vector of the superblock at row `i`, column `j` in the frame whose small copies
    /// are `coarse`, kept in `scouts`.
    fn scout_in(
        &self,
        scouts: &[OnceLock<Mv>],
        coarse: &Coarse,
        (i, j): (usize, usize),
    ) -> Option<Mv> {
        let found = scouts.get(i * self.size.1 + j)?;
        if let Some(&found) = found.get() {
            return Some(found);
        }
        let square = self.lean.source.square(i, j)?;
        let at = (j * 64, i * 64);
        // Found here even if another thread is finding it: both find the same, and
        // neither waits.
        let mv = coarse.superblock_of(&square.means().eighth, at, REACH);
        Some(*found.get_or_init(|| mv))
    }

    /// Searches the superblock at column `c` of tile `t`'s row `k`, working in `work`.
    fn search(&self, (t, k, c): (usize, usize, usize), work: &mut Work<T>) -> Option<()> {
        let (tile, r) = self.top(t, k)?;
        let (lean, frame) = (self.lean, self.lean.frame);
        let source = lean.source.square(r / SB4, c / SB4)?;
        // A frame nothing predicts from starts from how its references' blocks moved,
        // and looks on the small copies only where they say nothing.
        let centre = (
            (c * 4 + 32).min(frame.width - 1),
            (r * 4 + 32).min(frame.height - 1),
        );
        let moved = lean.moves.towards(centre);
        let scouted = !lean.leaf || moved.is_none();
        let mut starts = match scouted {
            true => beside(|i, j| self.scout(i, j), self.size, (r / SB4, c / SB4)),
            false => Vec::new(),
        };
        let mut back_starts = match (lean.back, scouted) {
            (Some(_), true) => beside(|i, j| self.scout_back(i, j), self.size, (r / SB4, c / SB4)),
            _ => Vec::new(),
        };
        if let Some([first, second]) = moved {
            let whole = |mv: Mv| [mv[0] & !7, mv[1] & !7];
            starts.push(whole(first));
            back_starts.push(whole(second));
        }
        let mut cell = cell::Cell {
            tools: self.tools,
            dims: Dims {
                width: frame.width,
                height: frame.height,
                mi_cols: frame.mi_cols,
                mi_rows: frame.mi_rows,
            },
            tile,
            source,
            reference: lean.reference,
            coarse: lean.coarse,
            back: lean.back,
            moves: lean.moves,
            coefficients: lean.coefficients,
            bounds: match lean.leaf {
                true => lean.effort.bounds_between(),
                false => lean.effort.bounds(),
            },
            work,
        };
        let (node, grid, again) = cell.search(r, c, [&starts, &back_starts]);
        let mut bands = self.recon.get(r / SB4)?.bands.write().ok()?;
        for (plane, (band, samples)) in bands.iter_mut().zip(&work.samples).enumerate() {
            let (sub, side) = (plane.min(1), 64 >> plane.min(1));
            band.put(((c * 4) >> sub, (r * 4) >> sub), (side, side), samples);
        }
        drop(bands);
        *self.cell(r, c)?.write().ok()? = Some(Cell {
            node: Some(node),
            grid,
            again,
        });
        Some(())
    }

    /// Makes the small copies of superblock row `k`, which holds its last samples, and
    /// fills the frame's borders beside it, and above or below it for the first and the
    /// last row: no job reads the row's samples in the planes after this.
    fn finish(&self, k: usize) -> Option<()> {
        let strip = self.recon.get(k)?;
        let frame = self.lean.frame;
        let mut bands = strip.bands.write().ok()?;
        let [luma, ..] = &*bands;
        let mut small = strip.small.lock().ok()?;
        let from = (luma.from(0, 64 * k as i64), luma.stride());
        let (quarter, eighth) = &mut *small;
        crate::coarse::fill(from, (quarter, eighth));
        for (plane, band) in bands.iter_mut().enumerate() {
            let (w, h) = frame.visible(plane);
            band.extend(w, h);
        }
        Some(())
    }

    /// What the 4 × 4 blocks of the part `part` of the frame were coded with.
    fn grid(&self, part: TileRect) -> Option<Grid> {
        let frame = self.lean.frame;
        let mut grid = Grid::of_tile(frame.mi_cols, frame.mi_rows, part);
        let first = (part.row_start / SB4 * SB4, part.col_start / SB4 * SB4);
        for r in (first.0..part.row_end).step_by(SB4) {
            for c in (first.1..part.col_end).step_by(SB4) {
                let cell = self.cell(r, c)?.read().ok()?;
                grid.merge(&cell.as_ref()?.grid, part.row_start);
            }
        }
        Some(grid)
    }

    /// The symbols of tile `t`'s row `k`, whose blocks are then let go.
    fn find(&self, t: usize, k: usize) -> Option<Tokens> {
        let (tile, r) = self.top(t, k)?;
        let of_tile = self.tiles.get(t)?;
        // The row after may wait for this one from now on, so it is told if this one stops
        // before its symbols are begun.
        let mut guard = of_tile.abandon(k)?;
        let grid = self.grid(TileRect {
            row_start: r.saturating_sub(ROWS_ABOVE).max(tile.row_start),
            row_end: (r + SB4).min(tile.row_end),
            ..tile
        })?;
        let mut nodes = Vec::new();
        for c in (tile.col_start..tile.col_end).step_by(SB4) {
            let mut cell = self.cell(r, c)?.write().ok()?;
            nodes.push((r, c, cell.as_mut()?.node.take()?));
        }
        let of = (&grid, nodes.as_slice());
        let tokens = self.lean.coding.row(of_tile, of, k, &self.places)?;
        guard.finished = true;
        Some(tokens)
    }
}

#[cfg(test)]
mod tests;
