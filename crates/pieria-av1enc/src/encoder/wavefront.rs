//! Searching a tile's superblock rows in parallel, as a wavefront: a row's superblock waits
//! only for the superblock above and to the right of it, whose reconstruction and grid are
//! the last it reads of the row before (intra prediction's above-right samples reach at most
//! 64 samples past the superblock, the motion vector stack one 4 × 4 column and
//! [`ROWS_ABOVE`] rows), so every superblock is searched from exactly what it would read in
//! raster order, whatever the thread count. Each row works in a band of its own; the row
//! before hands on its bottom sample row and grid rows, superblock by superblock, as it
//! finishes them.

use std::ops::Range;
use std::sync::{Condvar, Mutex, MutexGuard};

use crate::forward::Forward;
use crate::frame::{Entry, FrameState, ROWS_ABOVE, SB4, TileRect, TileState};
use crate::inter::Reference;
use crate::parallel;
use crate::preset::Effort;
use crate::search::Search;

use super::tiled::Row;

#[cfg(test)]
mod waits;

/// What a superblock row has finished, for the row after it.
#[derive(Default)]
pub(super) struct Edge {
    /// How many of its superblocks are finished.
    done: usize,
    /// Whether it stopped before finishing them all.
    abandoned: bool,
    /// Its bottom sample row of each plane, across the tile.
    samples: [Vec<u16>; 3],
    /// Its bottom [`ROWS_ABOVE`] grid rows, across the tile.
    grid: Vec<Entry>,
}

/// The edges of one tile's rows, each with the condition the row after waits on.
pub(super) type Edges = Vec<(Mutex<Edge>, Condvar)>;

/// Marks a row abandoned if it stops before finishing, so the row after stops waiting.
struct Abandon<'a> {
    edge: &'a (Mutex<Edge>, Condvar),
    finished: bool,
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

/// What every row of a frame's search shares.
pub(super) struct Wave<'a> {
    pub(super) frame: &'a FrameState,
    pub(super) forward: &'a Forward,
    pub(super) coefficients: bool,
    pub(super) reference: Option<&'a Reference<'a>>,
    pub(super) effort: Effort,
}

impl Wave<'_> {
    /// The superblock rows of `tiles` searched on up to `threads` threads, which take them
    /// a tile at a time in turn; given by tile, each tile's rows in order. A tile with a row
    /// that couldn't finish is searched again on the calling thread.
    pub(super) fn search(&self, tiles: &[TileRect], threads: usize) -> Vec<Vec<Row>> {
        let found = self.over(tiles, threads, |_, tile, r, edges| self.row(tile, r, edges));
        let mut out: Vec<Vec<Row>> = tiles.iter().map(|_| Vec::new()).collect();
        let mut failed = vec![false; tiles.len()];
        for (t, row) in found {
            match (row, out.get_mut(t)) {
                (Some(row), Some(list)) => list.push(row),
                _ => failed.get_mut(t).into_iter().for_each(|f| *f = true),
            }
        }
        for ((tile, list), failed) in tiles.iter().zip(&mut out).zip(failed) {
            if failed {
                let edges = new_edges(*tile);
                let rows = (tile.row_start..tile.row_end).step_by(SB4);
                *list = rows.filter_map(|r| self.row(*tile, r, &edges)).collect();
            }
        }
        out
    }

    /// `job` for every superblock row of `tiles`, on up to `threads` threads: its number
    /// counting through the tiles, its tile, its first 4 × 4 block row and its tile's edges.
    /// Gives each row's tile and result, in order.
    pub(super) fn over<T: Send>(
        &self,
        tiles: &[TileRect],
        threads: usize,
        job: impl Fn(usize, TileRect, usize, &Edges) -> Option<T> + Sync,
    ) -> Vec<(usize, Option<T>)> {
        let rows: Vec<(usize, usize)> = tiles
            .iter()
            .enumerate()
            .flat_map(|(t, tile)| {
                (tile.row_start..tile.row_end)
                    .step_by(SB4)
                    .map(move |r| (t, r))
            })
            .collect();
        let edges: Vec<Edges> = tiles.iter().map(|tile| new_edges(*tile)).collect();
        let order = turns(tiles);
        let found = parallel::map(order.len(), threads, |n| {
            let i = order.get(n).copied()?;
            let (t, r) = rows.get(i).copied()?;
            job(i, *tiles.get(t)?, r, edges.get(t)?)
        });
        let mut out: Vec<(usize, Option<T>)> = rows.iter().map(|&(t, _)| (t, None)).collect();
        for (i, result) in order.into_iter().zip(found) {
            if let Some(slot) = out.get_mut(i) {
                slot.1 = result;
            }
        }
        out
    }

    /// Searches the superblock row at 4 × 4 block row `r` of `tile`, taking the row before's
    /// edge from `edges` as it needs it and giving its own; none if the row before stopped.
    fn row(&self, tile: TileRect, r: usize, edges: &Edges) -> Option<Row> {
        let mut nodes = Vec::new();
        let band = self.frame.band(tile, r);
        let state = self.row_with(tile, r, edges, band, |search, c| {
            nodes.push((r, c, search.superblock(r, c)));
        })?;
        Some(Row {
            r,
            nodes,
            recon: state.recon,
            grid: state.grid,
        })
    }

    /// Goes through the superblock row at 4 × 4 block row `r` of `tile` in `band`, with
    /// `each` for every superblock (given its column), taking the row before's edge from
    /// `edges` as it needs it and giving its own; none if the row before stopped. Gives the
    /// band back.
    pub(super) fn row_with<'s>(
        &'s self,
        tile: TileRect,
        r: usize,
        edges: &Edges,
        band: TileState<'s>,
        mut each: impl FnMut(&mut Search<'s>, usize),
    ) -> Option<TileState<'s>> {
        let k = (r - tile.row_start) / SB4;
        let mine = edges.get(k)?;
        let mut guard = Abandon {
            edge: mine,
            finished: false,
        };
        let before = k.checked_sub(1).and_then(|j| edges.get(j));
        let mut search = Search::new(band, self.forward, self.coefficients, self.reference)
            .with_effort(self.effort);
        let columns: Vec<usize> = (tile.col_start..tile.col_end).step_by(SB4).collect();
        let mut taken = 0;
        for (j, &c) in columns.iter().enumerate() {
            if let Some(before) = before {
                let needed = (j + 2).min(columns.len());
                if taken < needed {
                    let ready = wait(before, needed)?;
                    take(&ready, search.state_mut(), r, taken..ready.done);
                    taken = ready.done;
                }
            }
            each(&mut search, c);
            give(mine, search.state_mut(), r, c);
        }
        guard.finished = true;
        Some(search.finish())
    }
}

/// The order threads take the superblock rows of `tiles` in, each numbered as it comes
/// counting through the tiles: every tile's first row, then every tile's second, and so on.
/// A row waits only for the row before it in its own tile, which comes before it here too,
/// so rows of different tiles never hold each other up, where a tile's own rows do wherever
/// the row before is the slower.
fn turns(tiles: &[TileRect]) -> Vec<usize> {
    let counts = tiles
        .iter()
        .map(|tile| (tile.row_end.saturating_sub(tile.row_start)).div_ceil(SB4));
    let counts: Vec<usize> = counts.collect();
    let mut order = Vec::with_capacity(counts.iter().sum());
    for k in 0..counts.iter().copied().max().unwrap_or(0) {
        let mut first = 0;
        for &count in &counts {
            if k < count {
                order.push(first + k);
            }
            first += count;
        }
    }
    order
}

/// The edges of `tile`'s rows, before any is finished.
fn new_edges(tile: TileRect) -> Edges {
    let w = (tile.col_end.div_ceil(SB4) - tile.col_start / SB4) * 64;
    let w4 = tile.col_end - tile.col_start;
    (tile.row_start..tile.row_end)
        .step_by(SB4)
        .map(|_| {
            let edge = Edge {
                samples: [vec![0; w], vec![0; w / 2], vec![0; w / 2]],
                grid: vec![Entry::default(); w4 * ROWS_ABOVE],
                ..Edge::default()
            };
            (Mutex::new(edge), Condvar::new())
        })
        .collect()
}

/// The edge of the row before once `needed` of its superblocks are finished; none if it
/// stopped first.
fn wait(edge: &(Mutex<Edge>, Condvar), needed: usize) -> Option<MutexGuard<'_, Edge>> {
    let guard = edge.0.lock().ok()?;
    let guard = edge
        .1
        .wait_while(guard, |e| e.done < needed && !e.abandoned)
        .ok()?;
    (!guard.abandoned).then_some(guard)
}

/// Copies the superblocks `columns` (counted from the tile's first) of the row before's
/// finished edge into the rows above the band of the row at 4 × 4 block row `r`: the part
/// finished since the last copy, the rest being there already.
fn take(edge: &Edge, state: &mut TileState<'_>, r: usize, columns: Range<usize>) {
    let tile = state.tile;
    for (plane, (samples, recon)) in edge.samples.iter().zip(&mut state.recon).enumerate() {
        let sub = usize::from(plane > 0);
        let from = (columns.start * 64) >> sub;
        let to = ((columns.end * 64) >> sub).min(samples.len());
        let Some(src) = samples.get(from..to) else {
            continue;
        };
        let x = ((tile.col_start * 4) >> sub) + from;
        let dst = recon.row_mut(x, ((r * 4) >> sub) - 1, src.len());
        let n = dst.len().min(src.len());
        if let (Some(dst), Some(src)) = (dst.get_mut(..n), src.get(..n)) {
            dst.copy_from_slice(src);
        }
    }
    let w4 = tile.col_end - tile.col_start;
    let (from, to) = (columns.start * SB4, (columns.end * SB4).min(w4));
    for (i, line) in edge.grid.chunks(w4.max(1)).enumerate() {
        let Some(row) = (r + i).checked_sub(ROWS_ABOVE) else {
            continue;
        };
        for (j, &e) in line.iter().enumerate().take(to).skip(from) {
            state.grid.fill(row, tile.col_start + j, 1, e);
        }
    }
}

/// Hands on the bottom sample row and grid rows of the superblock at `r`, `c`, now finished,
/// to the row after.
fn give(edge: &(Mutex<Edge>, Condvar), state: &mut TileState<'_>, r: usize, c: usize) {
    let tile = state.tile;
    if let Ok(mut e) = edge.0.lock() {
        for (plane, (samples, recon)) in e.samples.iter_mut().zip(&state.recon).enumerate() {
            let sub = usize::from(plane > 0);
            let (from, len) = (((c - tile.col_start) * 4) >> sub, 64 >> sub);
            let y = ((r * 4 + 64) >> sub) - 1;
            let src = recon.row((c * 4) >> sub, y, len);
            if let Some(dst) = samples.get_mut(from..from + src.len()) {
                dst.copy_from_slice(src);
            }
        }
        let w4 = tile.col_end - tile.col_start;
        let last = r + SB4;
        for (i, line) in e.grid.chunks_mut(w4.max(1)).enumerate() {
            let row = last + i - ROWS_ABOVE;
            for col in c..(c + SB4).min(tile.col_end) {
                if let Some(slot) = line.get_mut(col - tile.col_start) {
                    *slot = state.grid.entry(row, col);
                }
            }
        }
        e.done += 1;
    }
    edge.1.notify_all();
}

#[cfg(test)]
mod tests {
    use super::turns;
    use crate::frame::{SB4, TileRect};

    #[test]
    fn rows_are_taken_from_each_tile_in_turn_and_in_their_own_order() {
        // Tiles of three, one and two superblock rows, their rows listed tile by tile.
        let tile = |row_start, rows| TileRect {
            row_start,
            row_end: row_start + rows * SB4,
            col_start: 0,
            col_end: 2 * SB4,
        };
        let tiles = [tile(0, 3), tile(0, 1), tile(3 * SB4, 2)];
        let rows: Vec<(usize, usize)> = tiles
            .iter()
            .enumerate()
            .flat_map(|(t, tile)| {
                (tile.row_start..tile.row_end)
                    .step_by(SB4)
                    .map(move |r| (t, r))
            })
            .collect();
        let order = turns(&tiles);
        let taken: Vec<(usize, usize)> = order.iter().map(|&i| rows[i]).collect();
        let fourth = 3 * SB4;
        assert_eq!(
            taken,
            [
                (0, 0),
                (1, 0),
                (2, fourth),
                (0, SB4),
                (2, fourth + SB4),
                (0, 2 * SB4)
            ]
        );
        // A row never comes before the one it waits for, which one thread alone relies on.
        for t in 0..tiles.len() {
            let own: Vec<usize> = taken.iter().filter(|x| x.0 == t).map(|x| x.1).collect();
            assert!(own.is_sorted(), "{own:?}");
        }
    }
}
