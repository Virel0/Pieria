//! An inter frame of the fast preset coded on several threads as one flow of jobs, each
//! started as soon as what it reads is there, on threads started once for the frame. With
//! this preset nothing about a frame waits for the whole of the step before: superblocks are
//! searched apart ([`Apart`]), the in-loop filters' strengths follow from the quantizer, and
//! the symbols of a superblock row follow from its blocks and those just above it. So the
//! jobs are ([`plan`] says which comes next):
//!
//! - **a superblock searched**, from the picture and the reference alone;
//! - **a tile's superblock row tried again** as intra blocks where the search asked for it,
//!   once the row's superblocks are searched, each of them after the superblock above and to
//!   the right of it in the row before, as in the wavefront of other presets;
//! - **its symbols found**, once that is done, and then **coded** in the tile's order
//!   (`symbols`);
//! - **a superblock row of the frame filtered** ([`filter`]), once it and the rows above and
//!   below it hold their last samples.
//!
//! What a job leaves for others lies behind a lock of its own: a superblock's blocks in its
//! [`Cell`], a superblock row's samples in its bands of the planes. Every job reads exactly
//! what it would if the steps ran one after another, so the stream is the same.

mod again;
mod filter;
mod plan;
mod source;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::thread;

use pieria_core::Error;

use crate::cdef::{Choices, set_by_quantizer};
use crate::cdf::Cdfs;
use crate::deblock::{Area, LoopFilter, by_quantizer};
use crate::ec::tokens::Tokens;
use crate::frame::{FrameState, Grid, Mv, Node, ROWS_ABOVE, SB4, TileRect};
use crate::inter::Reference;
use crate::plane::Plane;
use crate::search::retry::Retry;
use crate::tools::Filters;

use super::apart::{Apart, beside};
use super::symbols::{self, Coder};
use super::tiled::{Coding, Written};
use super::{Coded, Encoder, Picture};
use again::Passed;
use filter::{FilterRows, Strip};
use plan::{Plan, Step};
pub(super) use source::{INVALID, Source};

/// What searching a superblock leaves.
struct Cell {
    /// Its partition, until its symbols are found.
    node: Option<Node>,
    /// What its 4 × 4 blocks were coded with.
    grid: Grid,
    /// The blocks to try again as intra blocks.
    again: Vec<Retry>,
}

/// What coding a frame as a flow needs.
pub(super) struct Flow<'a> {
    /// The frame's sizes and quantizer: its planes and grid are empty, those of the flow
    /// standing in for them.
    pub(super) frame: &'a FrameState,
    /// The picture.
    pub(super) source: Source<'a>,
    /// What the search of a superblock needs.
    pub(super) apart: Apart<'a>,
    /// The tiles' writing.
    pub(super) coding: Coding<'a>,
}

/// A frame in hand: what its jobs leave for each other.
struct Hand<'a> {
    flow: &'a Flow<'a>,
    tiles: Vec<symbols::Tile>,
    /// Superblock rows and columns.
    size: (usize, usize),
    /// Each superblock's vector from the coarse search, found by the first thread to ask.
    scouts: Vec<OnceLock<Mv>>,
    /// The superblocks searched, by rows.
    cells: Vec<RwLock<Option<Cell>>>,
    /// Each superblock row of the reconstruction, as its strip of every plane.
    recon: Vec<Vec<Strip<'a>>>,
    /// Each tile's rows, tried again.
    passed: Vec<Vec<Passed>>,
    /// The in-loop filters, if the frame has any.
    filters: Option<FilterRows<'a>>,
    places: Cdfs,
    /// Whether the picture holds a sample past its bit depth.
    invalid: AtomicBool,
}

/// Ends the work for every thread if this one stops before it is told to.
struct Fail<'a> {
    shared: &'a (Mutex<Plan>, Condvar),
    finished: bool,
}

impl Drop for Fail<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut plan) = self.shared.0.lock() {
                plan.fail();
            }
            self.shared.1.notify_all();
        }
    }
}

impl Flow<'_> {
    /// Codes the frame, its reconstruction with the in-loop filters into `recon`, planes
    /// whose samples may be anything. Gives the tiles as [`Coding::assemble`] takes them;
    /// none if a thread stopped short, the frame then to be coded again some other way.
    /// Refused if the picture holds a sample past its bit depth.
    pub(super) fn run(&self, recon: &mut [Plane; 3]) -> Result<Option<Vec<Written>>, Error> {
        let frame = self.frame;
        let size = (frame.mi_rows.div_ceil(SB4), frame.mi_cols.div_ceil(SB4));
        let tiles = self.coding.tiles();
        let rects: Vec<TileRect> = tiles.iter().map(|tile| tile.rect).collect();
        let lanes = self.coding.lanes(&tiles);
        let filters = self.coding.filters;
        let filters = FilterRows::new(Area::of(frame), filters);
        let plan = Plan::new(&rects, lanes, filters.as_ref().map_or(0, |_| size.0));
        let hand = Hand {
            flow: self,
            size,
            scouts: (0..size.0 * size.1).map(|_| OnceLock::new()).collect(),
            cells: (0..size.0 * size.1).map(|_| RwLock::new(None)).collect(),
            recon: strips(recon),
            passed: tiles
                .iter()
                .map(|tile| (0..tile.rows()).map(|_| Passed::default()).collect())
                .collect(),
            tiles,
            filters,
            places: Cdfs::places(),
            invalid: AtomicBool::new(false),
        };
        let threads = self.coding.threads.min(plan.jobs());
        let shared = (Mutex::new(plan), Condvar::new());
        let work = || hand.work(&shared);
        thread::scope(|scope| start(scope, &work, threads));
        if hand.invalid.load(Ordering::Relaxed) {
            return Err(INVALID);
        }
        let plan = shared.0.into_inner().ok();
        Ok(plan.and_then(Plan::lanes).and_then(symbols::written))
    }
}

/// Has `work` run on `count` threads, this one among them: it starts two that share the
/// others between them, works, and waits for those two. So the thread that codes the frame
/// starts a few threads before it works, not all of them, and every thread is waited for
/// by the one that started it. A thread that can't be started is done without, as are
/// those it would have started.
fn start<'scope, F>(scope: &'scope thread::Scope<'scope, '_>, work: &'scope F, count: usize)
where
    F: Fn() -> Option<()> + Sync,
{
    let others = count.saturating_sub(1);
    let shares = [others / 2, others - others / 2];
    let started = shares.map(|share| {
        let more = move || start(scope, work, share);
        (share > 0).then(|| thread::Builder::new().spawn_scoped(scope, more).ok())
    });
    if count > 0 {
        work();
    }
    for handle in started.into_iter().flatten().flatten() {
        // A thread that stopped short has said so in what the threads share.
        let _ = handle.join();
    }
}

/// How many superblocks a thread takes to search at once at most, so that it asks for work,
/// which only one thread does at a time, once for several.
const BATCH: usize = 4;

/// The superblocks a thread searches before it asks for more work: tile, row and column.
type Batch = [Option<(usize, usize, usize)>; BATCH];

/// The superblocks a thread is given beside the first.
type More = [Option<(usize, usize, usize)>; BATCH - 1];

/// What a thread did, to be told to the others.
enum Done {
    Searched(Batch),
    Again(usize, usize),
    Found(usize, usize, Tokens),
    Coded(usize, Coder, usize),
    Filtered,
}

impl Hand<'_> {
    /// One thread's share: jobs from `shared` until none is left.
    fn work(&self, shared: &(Mutex<Plan>, Condvar)) -> Option<()> {
        let mut guard = Fail {
            shared,
            finished: false,
        };
        let mut done = Done::Filtered;
        loop {
            let mut plan = shared.0.lock().ok()?;
            match std::mem::replace(&mut done, Done::Filtered) {
                Done::Searched(batch) => {
                    for (t, k, _) in batch.into_iter().flatten() {
                        plan.searched(t, k)?;
                    }
                }
                Done::Again(t, k) => plan.tried(t, k)?,
                Done::Found(t, k, tokens) => plan.writing.found(t, k, tokens)?,
                Done::Coded(t, coder, symbols) => plan.writing.coded(t, coder, symbols)?,
                Done::Filtered => {}
            }
            let (step, more) = next(plan, &shared.1, self.flow.coding.threads)?;
            done = match step {
                Step::Search(t, k, c) => {
                    let mut batch: Batch = [None; BATCH];
                    let all = std::iter::once(Some((t, k, c))).chain(more);
                    for (slot, one) in batch.iter_mut().zip(all) {
                        *slot = one;
                    }
                    for (t, k, c) in batch.into_iter().flatten() {
                        self.search(t, k, c)?;
                    }
                    Done::Searched(batch)
                }
                Step::Again(t, k) => {
                    self.again(t, k)?;
                    Done::Again(t, k)
                }
                Step::Write(symbols::Step::Find(t, k)) => Done::Found(t, k, self.find(t, k)?),
                Step::Write(symbols::Step::Code(t, mut coder, tokens)) => {
                    coder.writer.replay(&tokens, &mut coder.cdfs);
                    Done::Coded(t, coder, tokens.len())
                }
                Step::Filter(k) => {
                    self.filter(k)?;
                    Done::Filtered
                }
                Step::Write(_) | Step::Wait | Step::Stop => break,
            };
        }
        guard.finished = true;
        Some(())
    }

    /// The first 4 × 4 block row of tile `t`'s superblock row `k`.
    fn top(&self, t: usize, k: usize) -> Option<(TileRect, usize)> {
        let tile = self.tiles.get(t)?.rect;
        Some((tile, tile.row_start + k * SB4))
    }

    /// The superblock at 4 × 4 block `r`, `c`.
    fn cell(&self, r: usize, c: usize) -> Option<&RwLock<Option<Cell>>> {
        self.cells.get(r / SB4 * self.size.1 + c / SB4)
    }

    /// None, and the picture marked invalid, if `part` of it holds a sample past its bit
    /// depth.
    fn check(&self, part: &[Plane]) -> Option<()> {
        let holds = self.flow.source.holds(part);
        self.invalid.fetch_or(!holds, Ordering::Relaxed);
        holds.then_some(())
    }

    /// Searches the superblock at column `c` of tile `t`'s row `k`.
    fn search(&self, t: usize, k: usize, c: usize) -> Option<()> {
        let (tile, r) = self.top(t, k)?;
        let flow = self.flow;
        let own = flow.source.superblock(r, c);
        self.check(&own)?;
        let scout = |i: usize, j: usize| {
            let found = self.scouts.get(i * self.size.1 + j)?;
            if let Some(&found) = found.get() {
                return Some(found);
            }
            let (r, c) = (i * SB4, j * SB4);
            let near = flow.source.luma(r, c);
            // Its own search may not have checked it yet.
            self.check(std::slice::from_ref(&near))?;
            Some(*found.get_or_init(|| flow.apart.scout(flow.frame, &near, r, c)))
        };
        let starts = beside(scout, self.size, (r / SB4, c / SB4));
        let mut state = flow.frame.cell(tile, r, c);
        state.source = &own;
        let (node, samples, grid, again) = flow.apart.cell(state, (r, c), &starts);
        let bands = self.recon.get(r / SB4)?;
        for (band, src) in bands.iter().zip(&samples) {
            src.copy_into(&mut *band.band.write().ok()?, 0);
        }
        *self.cell(r, c)?.write().ok()? = Some(Cell {
            node: Some(node),
            grid,
            again,
        });
        Some(())
    }

    /// What the 4 × 4 blocks of the part `part` of the frame were coded with.
    fn grid(&self, part: TileRect) -> Option<Grid> {
        let frame = self.flow.frame;
        let mut grid = Grid::of_tile(frame.mi_cols, frame.mi_rows, part);
        let first = part.row_start / SB4 * SB4;
        for r in (first..part.row_end).step_by(SB4) {
            for c in (part.col_start..part.col_end).step_by(SB4) {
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
        let tokens = self.flow.coding.row(of_tile, of, k, &self.places)?;
        guard.finished = true;
        Some(tokens)
    }

    /// Filters the frame's superblock row `k`.
    fn filter(&self, k: usize) -> Option<()> {
        let filters = self.filters.as_ref()?;
        let grid = self.grid(filters.reads(k))?;
        filters.filter(k, &grid, &self.recon)
    }
}

/// The next step of `plan` that isn't to wait, waited for if need be; with a superblock to
/// search, more of them for the same thread, of `threads`.
fn next(mut plan: MutexGuard<'_, Plan>, more: &Condvar, threads: usize) -> Option<(Step, More)> {
    loop {
        match plan.step() {
            Step::Wait => {
                plan.waiting += 1;
                plan = more.wait(plan).ok()?;
                plan.waiting -= 1;
            }
            Step::Stop => {
                more.notify_all();
                return Some((Step::Stop, [None; BATCH - 1]));
            }
            step => {
                let others = match step {
                    Step::Search(..) => plan.more_searches(threads),
                    _ => [None; BATCH - 1],
                };
                // One thread is woken for a job, and wakes the next if there is another.
                if plan.waiting > 0 && plan.more() {
                    more.notify_one();
                }
                return Some((step, others));
            }
        }
    }
}

/// The superblock rows of `planes`, each as its strip of every plane.
fn strips(planes: &mut [Plane; 3]) -> Vec<Vec<Strip<'_>>> {
    let mut rows: Vec<Vec<Strip<'_>>> = Vec::new();
    for (plane, p) in planes.iter_mut().enumerate() {
        let tall = 64 >> plane.min(1);
        for (k, band) in p.bands_mut(tall, tall).into_iter().enumerate() {
            match rows.get_mut(k) {
                Some(row) => row.push(Strip::new(band)),
                None => rows.push(vec![Strip::new(band)]),
            }
        }
    }
    rows
}

impl Encoder {
    /// Codes `picture` as [`Encoder::attempt`] does, on several threads as a flow, if it is
    /// a frame one can code: an inter frame of the fast preset without loop restoration,
    /// whose filters are chosen from the frame before them. None if it isn't, or if a thread
    /// stopped short, for the caller to code it the other way; inside, none if the frame's
    /// OBUs would be more than its bound.
    #[allow(clippy::type_complexity, reason = "an attempt that may not be made")]
    pub(super) fn flow(
        &self,
        picture: &Picture<'_>,
        qindex: u8,
        coefficients: bool,
        (reference, cdfs, carried): (&Reference<'_>, &Cdfs, bool),
    ) -> Result<Option<Option<Coded>>, Error> {
        let (threads, effort) = (self.threads.get(), self.preset.effort());
        if threads < 2 || !effort.fast || self.tools.restoration {
            return Ok(None);
        }
        let source = self.source(picture)?;
        let mut frame = self.bare_frame(qindex);
        let filters = self.known_filters(&frame);
        let (width, rows) = frame.padded();
        let mut recon = self.spare.planes(width, rows);
        // No frame coded this way takes more.
        self.spare.clear();
        let flow = Flow {
            frame: &frame,
            source,
            apart: Apart {
                forward: &self.forward,
                coefficients,
                reference,
                effort,
            },
            coding: Coding {
                frame: &frame,
                layout: &self.layout,
                filters: &filters,
                cdfs,
                bound: self.bound(),
                inter: true,
                carried,
                threads,
            },
        };
        let Some(written) = flow.run(&mut recon)? else {
            debug_assert!(false, "a frame's flow stopped short");
            return Ok(None);
        };
        let Some((obus, saved)) = flow.coding.assemble(written) else {
            self.spare.keep(recon);
            return Ok(Some(None));
        };
        frame.recon = recon;
        Ok(Some(Some(self.coded(frame, obus, saved))))
    }

    /// The in-loop filters of `frame` for the fast preset without loop restoration, which
    /// follow from its quantizer alone. Every 64 × 64 block takes CDEF's one set: whether a
    /// block codes it follows from its blocks as they are written, and one that is skipped
    /// whole isn't filtered either way.
    fn known_filters(&self, frame: &FrameState) -> Filters {
        let cols = frame.mi_cols.div_ceil(SB4);
        let choices = || Choices {
            cols,
            idx: vec![0; cols * frame.mi_rows.div_ceil(SB4)],
        };
        let set = || (set_by_quantizer(frame.qindex), choices());
        Filters {
            lf: match self.tools.deblock {
                true => by_quantizer(frame.qindex),
                false => LoopFilter::default(),
            },
            cdef: self.tools.cdef.then(set),
            lr: None,
        }
    }
}

#[cfg(test)]
mod tests;
