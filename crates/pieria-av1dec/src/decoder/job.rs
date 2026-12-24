//! A frame on worker threads: its tiles read, each on any thread, and the frame then painted
//! and filtered by one, a row of superblocks at a time, its finished lines published for the
//! frames that predict from it.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use pieria_core::Error;

use super::filters::{AnyFilters, STEP, done_after, steps};
use super::frame::{Found, conceal, grids, picture};
use super::merge::{Left, Part, merge, part_grids};
use super::setup::{Read, Setup, Stored};
use super::tiles::{End, FromUnit, TileSource};
use crate::cdf::Cdfs;
use crate::frame::FrameCtx;
use crate::motion_field::MotionField;
use crate::painter::{Painter, Workspace};
use crate::picture::Image;
use crate::tape::{Reel, Tape};
use crate::tile::{Bounds, Scratch, Target, Tile};
use crate::tools::Tools;

/// What decoding a frame found, for the calling thread to count in the frames' order.
pub(super) type Report = Arc<OnceLock<(Found, Tools)>>;

/// A frame with the workers.
#[derive(Debug)]
pub(super) struct Task {
    pub(super) setup: Setup,
    /// The bytes of its temporal unit.
    pub(super) unit: Arc<[u8]>,
    /// What is kept of it, which other frames may hold already.
    pub(super) stored: Arc<Stored>,
    pub(super) report: Report,
    /// What its tiles start from, made by the first of them.
    start: OnceLock<Result<Start, Error>>,
    /// What reading each tile left, and then what the painter takes.
    parts: Mutex<Vec<Option<Part>>>,
    left: Mutex<Option<Left>>,
    /// Makes its first job panic, for a test.
    #[cfg(test)]
    pub(super) panics: bool,
}

/// What each of a frame's tiles is read with.
#[derive(Debug)]
struct Start {
    motion: Option<MotionField>,
    cdfs: Cdfs,
}

/// What a worker thread paints in, kept from job to job.
pub(super) type Worker = Option<Workspace>;

/// `lock`, whatever a thread that stopped left of it.
fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Task {
    /// The frame of `setup`, whose tiles are in `unit`.
    pub(super) fn new(setup: Setup, unit: Arc<[u8]>, stored: Arc<Stored>) -> Self {
        let tiles = setup.tiles.len();
        Self {
            setup,
            unit,
            stored,
            report: Report::default(),
            start: OnceLock::new(),
            parts: Mutex::new((0..tiles).map(|_| None).collect()),
            left: Mutex::new(None),
            #[cfg(test)]
            panics: false,
        }
    }

    /// The most bytes reading its tiles may leave on their tapes.
    pub(super) fn most_read(&self) -> usize {
        let data = self.setup.tiles.iter().map(|t| t.size).sum();
        let size = &self.setup.header.size;
        Tape::most(data, size.mi_rows as usize * size.mi_cols as usize)
    }

    /// Reads tile `number`.
    pub(super) fn read_tile(&self, number: usize) -> Result<(), Error> {
        #[cfg(test)]
        assert!(!self.panics, "a worker stopping, for a test");
        let start = self.start.get_or_init(|| {
            let cdfs = self.setup.start_cdfs();
            if !self.setup.saves_a_tiles_cdfs() {
                self.stored.set_cdfs(cdfs.clone());
            }
            let motion = self.setup.motion_field()?;
            Ok(Start { motion, cdfs })
        });
        let start = start.as_ref().map_err(Clone::clone)?;
        let (setup, limits) = (&self.setup, &self.setup.limits);
        let mut f = setup.ctx();
        f.motion = start.motion.as_ref();
        let at = setup.bounds(number);
        let (mut mi, mut cdef_idx, mut lr) = if setup.tiles.len() == 1 {
            let (mi, cdef_idx) = grids(f.mi_cols, f.mi_rows, limits, &setup.pools.blocks)?;
            (mi, cdef_idx, crate::restore::LrUnits::new(&f, limits)?)
        } else {
            part_grids(&f, at, limits, &setup.pools.blocks)?
        };
        let mut tools = Tools::default();
        let to = Target {
            mi: &mut mi,
            cdef_idx: &mut cdef_idx,
            lr: &mut lr,
            tools: &mut tools,
        };
        let mut source = FromUnit(&self.unit);
        let Some(place) = setup.tiles.get(number) else {
            return Ok(());
        };
        let symbols = source.open(number, place, !f.hdr.disable_cdf_update);
        let scratch = Scratch::new(f.mi_cols, f.mi_rows, limits)?;
        let mut tile = Tile::new(f, symbols, start.cdfs.clone(), to, at, scratch);
        let whole = tile.decode(|_, _, _| {});
        let (symbols, cdfs, scratch) = tile.finish();
        // First of all, as the next frame waits for them.
        if setup.saves_cdfs_of(number) {
            self.stored.set_cdfs(cdfs);
        }
        let end = source.close(number, symbols);
        let part = Part {
            tape: scratch.into_tape(),
            mi,
            cdef_idx,
            lr,
            end: if whole { end } else { End::Past },
            tools,
        };
        if let Some(slot) = held(&self.parts).get_mut(number) {
            *slot = Some(part);
        }
        Ok(())
    }

    /// Puts together what reading the frame's tiles left, once all are read, and keeps what
    /// the frames after it start from. Gives the bytes the tapes hold.
    pub(super) fn join(&self) -> Result<usize, Error> {
        let parts: Vec<Part> = held(&self.parts).drain(..).flatten().collect();
        let f = self.setup.ctx_unread();
        let bounds = |number| self.setup.bounds(number);
        let (limits, pools) = (&self.setup.limits, &self.setup.pools);
        let left = merge(&f, parts, bounds, limits, &pools.blocks)?;
        self.stored.set_read(Read::of(&self.setup.ctx(), &left.mi));
        let bytes = left.tapes.iter().flatten().map(Tape::bytes).sum();
        debug_assert!(bytes <= self.most_read(), "more than was set aside");
        *held(&self.left) = Some(left);
        Ok(bytes)
    }

    /// Paints the frame, its tiles read, and filters it. Gives what decoding it found, which is
    /// for the queue to report.
    pub(super) fn paint(&self, worker: &mut Worker) -> Result<(Found, Tools), Error> {
        let Some(mut left) = held(&self.left).take() else {
            return Err(Error::Thread);
        };
        let f = self.setup.ctx_unread();
        let (limits, pools) = (&self.setup.limits, &self.setup.pools);
        let canvas = picture(&f, limits, pools)?;
        let filters = AnyFilters::new(&f, &canvas, limits, &mut left.tools)?;
        self.stored.picture.begin(filters.shared(&canvas));
        let mut painting = Painting {
            task: self,
            f,
            canvas,
            workspace: worker.get_or_insert_with(Workspace::new),
            filters,
            step: 0,
        };
        painting.run(&mut left);
        left.mi.release(usize::MAX, &pools.blocks);
        Ok((left.found, left.tools))
    }

    /// Lets go every thread that waits for the frame, which won't be decoded to its end.
    pub(super) fn give_up(&self) {
        self.stored.give_up();
    }
}

/// A frame being painted.
struct Painting<'a> {
    task: &'a Task,
    f: FrameCtx<'a>,
    canvas: Image,
    workspace: &'a mut Workspace,
    filters: AnyFilters,
    /// The filters' next step.
    step: usize,
}

/// What is left to paint of a tile, none of a damaged one, and where the tile lies.
type Unpainted<'t> = (Option<Reel<'t>>, Bounds);

impl Painting<'_> {
    /// Paints the frame from what is `left` of reading it, and publishes it.
    fn run(&mut self, left: &mut Left) {
        let tapes = std::mem::take(&mut left.tapes);
        let mut tiles: Vec<Unpainted<'_>> = tapes
            .iter()
            .enumerate()
            .map(|(number, tape)| {
                let reel = tape.as_ref().map(Tape::reel);
                (reel, self.task.setup.bounds(number))
            })
            .collect();
        // An intra block copy may read any tile before its own, so there each is painted whole
        // before the next. Such a frame has no filters to follow the painting closely.
        let abreast = if self.f.hdr.allow_intrabc {
            1
        } else {
            usize::from(self.f.hdr.tile_info.tile_cols).max(1)
        };
        for tiles in tiles.chunks_mut(abreast) {
            let Some(&(
                _,
                Bounds {
                    row_start, row_end, ..
                },
            )) = tiles.first()
            else {
                continue;
            };
            for row in (row_start..row_end).step_by(self.f.sb4) {
                for tile in &mut *tiles {
                    self.superblocks(tile, row, left);
                }
                if !self.f.hdr.allow_intrabc {
                    self.filter(row + self.f.sb4, left);
                }
            }
        }
        self.filter(self.f.mi_rows, left);
    }

    /// Paints the row of superblocks from `row` of a tile, or conceals it.
    fn superblocks(&mut self, (reel, at): &mut Unpainted<'_>, row: usize, left: &mut Left) {
        let Some(reel) = reel else {
            let row_end = at.row_end.min(row + self.f.sb4);
            let rows = Bounds {
                row_start: row,
                row_end,
                ..*at
            };
            conceal(
                &mut self.canvas,
                &self.f,
                rows,
                self.task.setup.last.as_deref(),
            );
            return;
        };
        let mut painter = Painter {
            f: self.f,
            picture: &mut self.canvas,
            mi: &left.mi,
            tools: &mut left.tools,
            at: *at,
            with: self.workspace,
        };
        for col in (at.col_start..at.col_end).step_by(self.f.sb4) {
            painter.superblock(reel, row, col);
        }
    }

    /// Runs the filters over what may be filtered with the first `painted` rows of 4x4 blocks
    /// painted, and publishes the lines they are done with.
    fn filter(&mut self, painted: usize, left: &mut Left) {
        let whole = painted >= self.f.mi_rows;
        // The superblocks below what is painted predict from its last row as it is before the
        // filters, which a step may change up to its end.
        while self.step < steps(&self.f) && (whole || painted > (self.step + 1) * STEP) {
            let blocks = (&left.mi, &left.cdef_idx, &left.lr);
            self.filters.step(
                &self.f,
                &mut self.canvas,
                blocks,
                self.step,
                &mut left.tools,
            );
            self.step += 1;
            let lines = done_after(&self.f, self.step);
            self.filters.publish(&mut self.canvas, lines);
            self.task.stored.picture.publish(lines);
            // The next step reads the row of blocks above its own, and the painter that above
            // the superblocks not painted yet, which is further down.
            let read = ((self.step * STEP).saturating_sub(2)).min(left.mi.height);
            left.mi.release(read, &self.task.setup.pools.blocks);
        }
    }
}
