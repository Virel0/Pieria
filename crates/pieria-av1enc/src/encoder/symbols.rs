//! Writing a frame's tiles in two steps on several threads (`crate::ec::tokens`): the
//! symbols of each tile's superblock rows are found on any thread, as a wavefront
//! (`crate::write::row`), and each tile's arithmetic coder goes through its rows in order as
//! they are ready, on whichever thread is free. A tile is one chain of coding, so the coder
//! of the largest tile is what the frame waits for, and it starts with the tile's first row
//! instead of after the last.
//!
//! A row's superblock waits only for the one above and to the right of it, so the symbols
//! are those of the tile written in raster order, and the bytes those of
//! [`Coding::write_tile`], whatever the thread count.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;

use crate::cdf::Cdfs;
use crate::coeffs::Frame;
use crate::deblock::Area;
use crate::ec::SymbolWriter;
use crate::ec::tokens::Tokens;
use crate::frame::{Grid, Node, SB4, TileRect};
use crate::restore::code::Refs;
use crate::write::TileWriter;
use crate::write::row::{Below, restoration_refs};

use super::tiled::{Coding, Searched, Written};

/// What a superblock row has written, for the row after it.
struct Edge {
    /// How many of its superblocks are written.
    done: usize,
    /// Whether it stopped before writing them all.
    abandoned: bool,
    /// What those superblocks leave.
    below: Below,
}

/// The edges of one tile's rows, each with the condition the row after waits on.
type Edges = Vec<(Mutex<Edge>, Condvar)>;

/// Marks a row abandoned if it stops before finishing, so the row after stops waiting.
pub(super) struct Abandon<'a> {
    edge: &'a (Mutex<Edge>, Condvar),
    pub(super) finished: bool,
}

impl Drop for Abandon<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut edge) = self.edge.0.lock() {
                edge.abandoned = true;
            }
            self.edge.1.notify_all();
        }
    }
}

/// One tile to find the symbols of.
pub(super) struct Tile {
    pub(super) rect: TileRect,
    /// The loop restoration references each of its rows starts from.
    refs: Vec<[Refs; 3]>,
    /// What each of its rows leaves for the next.
    edges: Edges,
}

impl Tile {
    /// How many superblocks a row holds.
    fn across(&self) -> usize {
        (self.rect.col_end - self.rect.col_start).div_ceil(SB4)
    }

    /// How many superblock rows it holds.
    pub(super) fn rows(&self) -> usize {
        self.edges.len()
    }

    /// What marks row `k` abandoned unless told that the row is finished.
    pub(super) fn abandon(&self, k: usize) -> Option<Abandon<'_>> {
        Some(Abandon {
            edge: self.edges.get(k)?,
            finished: false,
        })
    }

    /// Whether row `k` stopped before it was finished.
    #[cfg(test)]
    pub(super) fn abandoned(&self, k: usize) -> bool {
        self.edges[k].0.lock().unwrap().abandoned
    }
}

/// A tile's arithmetic coder and the CDFs it adapts, laid out as [`Cdfs::flat`] does.
pub(super) struct Coder {
    pub(super) writer: SymbolWriter,
    pub(super) cdfs: Vec<u16>,
}

/// How many rows of a tile may have their symbols found, or be on the way, before its coder
/// has taken them: enough that a coder never waits for a row while threads are free, and
/// few enough that a tile of more rows than that never holds all its symbols at once.
const AHEAD: usize = 4;

/// How far one tile is.
#[derive(Default)]
pub(super) struct Lane {
    /// Each row's symbols, from when they are found until they are coded.
    pub(super) ready: Vec<Option<Tokens>>,
    /// How many rows, the last ones, can't have their symbols found yet: their blocks
    /// aren't all decided.
    pub(super) shut: usize,
    /// How many rows are handed out to have their symbols found.
    handed: usize,
    /// How many rows have their symbols found, and how many symbols those are.
    found: (usize, usize),
    /// How many rows are coded, and how many symbols those were.
    coded: (usize, usize),
    /// The coder, unless a thread is coding a row with it.
    coder: Option<Coder>,
}

impl Lane {
    /// The lane of a tile of `rows` rows, none of them found, which `coder` codes.
    pub(super) fn new(rows: usize, coder: Coder) -> Self {
        Self {
            ready: (0..rows).map(|_| None).collect(),
            coder: Some(coder),
            ..Self::default()
        }
    }

    /// A guess at the symbols still to code: those found, and for each row not found yet
    /// as many as the rows found hold on average.
    fn left(&self) -> usize {
        let (rows, symbols) = self.found;
        let unfound = self.ready.len() - rows;
        symbols - self.coded.1 + unfound * symbols / rows.max(1)
    }
}

/// What the threads share: every tile's lane, and whether a thread stopped short, which
/// ends the work for all of them.
#[derive(Default)]
pub(super) struct Shared {
    pub(super) lanes: Vec<Lane>,
    pub(super) failed: bool,
}

/// What a thread does next.
pub(super) enum Step {
    /// Codes the next row's symbols of that tile.
    Code(usize, Coder, Tokens),
    /// Finds the symbols of that tile's row of that number.
    Find(usize, usize),
    /// Waits for another thread's row.
    Wait,
    /// Nothing is left, or a thread stopped short.
    Stop,
}

impl Shared {
    /// The tile to code a row of: of those with a row ready and their coder free, the one
    /// with the most symbols left, and of those the first.
    pub(super) fn to_code(&self) -> Option<usize> {
        let codes = |lane: &Lane| {
            let next = lane.ready.get(lane.coded.0);
            lane.coder.is_some() && next.is_some_and(Option::is_some)
        };
        let open = self
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| codes(lane));
        let heaviest = open.rev().max_by_key(|(_, lane)| lane.left());
        heaviest.map(|(t, _)| t)
    }

    /// The tile to find a row of: of those with rows left that aren't [`AHEAD`] of their
    /// coder, the one with the fewest handed out, and of those the first.
    pub(super) fn to_find(&self) -> Option<usize> {
        let finds = |lane: &Lane| {
            lane.handed + lane.shut < lane.ready.len() && lane.handed - lane.coded.0 < AHEAD
        };
        let open = self
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| finds(lane));
        let turn = open.min_by_key(|(_, lane)| lane.handed);
        turn.map(|(t, _)| t)
    }

    /// Whether the row [`Shared::to_find`] gives waits for no other: the rows of its tile
    /// handed out before it are found.
    pub(super) fn finds_clear(&self) -> bool {
        let lane = self.to_find().and_then(|t| self.lanes.get(t));
        lane.is_some_and(|lane| lane.handed == lane.found.0)
    }

    /// The next thing to do. Coding comes first, since a tile's coder is the one chain
    /// nothing else can shorten and the frame is done when the longest is. Rows are found
    /// in turn through the tiles, which gives every coder rows early and keeps two rows of
    /// one tile from waiting on each other.
    pub(super) fn step(&mut self) -> Step {
        if self.failed {
            return Step::Stop;
        }
        if let Some(t) = self.to_code()
            && let Some(lane) = self.lanes.get_mut(t)
            && let Some(tokens) = lane.ready.get_mut(lane.coded.0).and_then(Option::take)
            && let Some(coder) = lane.coder.take()
        {
            return Step::Code(t, coder, tokens);
        }
        if let Some(t) = self.to_find()
            && let Some(lane) = self.lanes.get_mut(t)
        {
            lane.handed += 1;
            return Step::Find(t, lane.handed - 1);
        }
        let lanes = &mut self.lanes;
        match lanes.iter().all(|lane| lane.coded.0 == lane.ready.len()) {
            true => Step::Stop,
            false => Step::Wait,
        }
    }

    /// Takes back tile `t`'s coder after a row of `symbols` symbols.
    pub(super) fn coded(&mut self, t: usize, coder: Coder, symbols: usize) -> Option<()> {
        let lane = self.lanes.get_mut(t)?;
        lane.coder = Some(coder);
        lane.coded = (lane.coded.0 + 1, lane.coded.1 + symbols);
        Some(())
    }

    /// Takes the symbols found for row `k` of tile `t`.
    pub(super) fn found(&mut self, t: usize, k: usize, tokens: Tokens) -> Option<()> {
        let lane = self.lanes.get_mut(t)?;
        lane.found = (lane.found.0 + 1, lane.found.1 + tokens.len());
        *lane.ready.get_mut(k)? = Some(tokens);
        Some(())
    }
}

/// Ends the work for every thread if this one stops before it is told to.
struct Fail<'a> {
    shared: &'a (Mutex<Shared>, Condvar),
    finished: bool,
}

impl Drop for Fail<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut shared) = self.shared.0.lock() {
                shared.failed = true;
            }
            self.shared.1.notify_all();
        }
    }
}

/// Every tile written, from the lanes of a frame whose rows are all coded; none if one isn't.
pub(super) fn written(lanes: Vec<Lane>) -> Option<Vec<Written>> {
    let mut written = Vec::with_capacity(lanes.len());
    for lane in lanes {
        let coder = lane.coder.filter(|_| lane.coded.0 == lane.ready.len())?;
        let cdfs = Cdfs::from_flat(&coder.cdfs)?;
        written.push(coder.writer.finish().map(|bytes| (bytes, cdfs)));
    }
    Some(written)
}

impl Coding<'_> {
    /// The frame's tiles, none of their rows found.
    pub(super) fn tiles(&self) -> Vec<Tile> {
        let area = Area::of(self.frame);
        let tile = |n| {
            let rect = self.layout.rect(n);
            let lr = self.filters.lr.as_ref();
            let rows = (rect.row_start..rect.row_end).step_by(SB4);
            let edge = |_| {
                let below = Below::new(rect);
                (
                    Mutex::new(Edge {
                        done: 0,
                        abandoned: false,
                        below,
                    }),
                    Condvar::new(),
                )
            };
            Tile {
                rect,
                refs: lr.map_or_else(Vec::new, |lr| restoration_refs(lr, area, rect)),
                edges: rows.map(edge).collect(),
            }
        };
        (0..self.layout.count()).map(tile).collect()
    }

    /// The lanes of `tiles`, nothing written yet.
    pub(super) fn lanes(&self, tiles: &[Tile]) -> Vec<Lane> {
        let start = self.cdfs.flat();
        let lane = |tile: &Tile| {
            let coder = Coder {
                writer: SymbolWriter::new(true, self.bound),
                cdfs: start.clone(),
            };
            Lane::new(tile.rows(), coder)
        };
        tiles.iter().map(lane).collect()
    }

    /// Every tile of `searched` written on the frame's threads; none if a thread stopped
    /// short or a row couldn't be written, which [`Coding::write_tile`] then reports.
    pub(super) fn in_two_steps(&self, searched: &[Searched]) -> Option<Vec<Written>> {
        let tiles = self.tiles();
        let shared = Shared {
            lanes: self.lanes(&tiles),
            failed: false,
        };
        let shared = (Mutex::new(shared), Condvar::new());
        let places = Cdfs::places();
        let work = || self.work((&tiles, searched), &shared, &places);
        let rows: usize = tiles.iter().map(|tile| tile.edges.len()).sum();
        thread::scope(|scope| {
            let handles: Vec<_> = (1..self.threads.min(rows))
                .filter_map(|_| thread::Builder::new().spawn_scoped(scope, work).ok())
                .collect();
            work();
            for handle in handles {
                // A thread that stopped short has said so in `shared`.
                let _ = handle.join();
            }
        });
        let shared = shared.0.into_inner().ok()?;
        (!shared.failed).then_some(shared.lanes).and_then(written)
    }

    /// One thread's share: steps from `shared` until none is left.
    fn work(
        &self,
        (tiles, searched): (&[Tile], &[Searched]),
        shared: &(Mutex<Shared>, Condvar),
        places: &Cdfs,
    ) -> Option<()> {
        let mut guard = Fail {
            shared,
            finished: false,
        };
        loop {
            let mut state = shared.0.lock().ok()?;
            let step = loop {
                match state.step() {
                    Step::Wait => state = shared.1.wait(state).ok()?,
                    step => break step,
                }
            };
            drop(state);
            match step {
                Step::Code(t, mut coder, tokens) => {
                    coder.writer.replay(&tokens, &mut coder.cdfs);
                    let symbols = tokens.len();
                    drop(tokens);
                    shared.0.lock().ok()?.coded(t, coder, symbols)?;
                }
                Step::Find(t, k) => {
                    let tile = tiles.get(t)?;
                    let nodes = searched.get(t)?.get(k * tile.across()..)?;
                    let nodes = nodes.get(..tile.across().min(nodes.len()))?;
                    let of = (&self.frame.grid, nodes);
                    let tokens = self.row(tile, of, k, places)?;
                    shared.0.lock().ok()?.found(t, k, tokens)?;
                }
                Step::Wait | Step::Stop => break,
            }
            shared.1.notify_all();
        }
        guard.finished = true;
        shared.1.notify_all();
        Some(())
    }

    /// The symbols of row `k` of `tile`, whose superblocks are `nodes` and whose blocks and
    /// those above `grid` holds, taking what the row before leaves as it needs it and
    /// leaving its own; none if the row before stopped or a superblock couldn't be written.
    pub(super) fn row(
        &self,
        tile: &Tile,
        (grid, nodes): (&Grid, &[(usize, usize, Node)]),
        k: usize,
        places: &Cdfs,
    ) -> Option<Tokens> {
        let frame = self.frame;
        let coded = Frame {
            mi_cols: frame.mi_cols,
            mi_rows: frame.mi_rows,
            qindex: frame.qindex,
        };
        let mine = tile.edges.get(k)?;
        let mut guard = Abandon {
            edge: mine,
            finished: false,
        };
        let before = k.checked_sub(1).and_then(|j| tile.edges.get(j));
        let top = tile.rect.row_start + k * SB4;
        let refs = tile.refs.get(k).copied().unwrap_or_default();
        let start = (places.clone(), refs);
        let mut writer = TileWriter::of_row(grid, coded, (tile.rect, top), start, self.inter)
            .with_order(self.filters.order.as_ref());
        if let Some((cdef, choices)) = &self.filters.cdef {
            writer = writer.with_cdef(cdef.bits, choices);
        }
        if let Some(lr) = &self.filters.lr {
            writer = writer.with_restoration(lr, Area::of(frame));
        }
        writer.new_row();
        let mut taken = 0;
        for (j, (r, c, node)) in nodes.iter().enumerate() {
            if let Some(before) = before {
                let needed = (j + 2).min(nodes.len());
                if taken < needed {
                    let ready = wait(before, needed)?;
                    writer.take(&ready.below, taken..ready.done);
                    taken = ready.done;
                }
            }
            writer.superblock(node, *r, *c).ok()?;
            let mut edge = mine.0.lock().ok()?;
            writer.give(&mut edge.below, *c);
            edge.done += 1;
            drop(edge);
            mine.1.notify_all();
        }
        guard.finished = true;
        Some(writer.into_tokens())
    }
}

/// The edge of the row before once `needed` of its superblocks are written; none if it
/// stopped first.
fn wait(edge: &(Mutex<Edge>, Condvar), needed: usize) -> Option<MutexGuard<'_, Edge>> {
    let guard = edge.0.lock().ok()?;
    let guard = edge
        .1
        .wait_while(guard, |e| e.done < needed && !e.abandoned)
        .ok()?;
    (!guard.abandoned).then_some(guard)
}

#[cfg(test)]
mod tests;
