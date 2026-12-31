//! Searching an inter frame's superblocks apart, for the fast preset: each is decided as
//! inter blocks from the two pictures alone (`search::fast`), so all of them run at once, on
//! any thread, with no row waiting for another. A coarse search first gives every superblock
//! a vector to start from, and its neighbours' on all four sides. The few blocks to try
//! again as intra blocks, which do read their neighbours, then go through the wavefront,
//! where a row without any is only handed on.

use std::sync::{Mutex, OnceLock};

use crate::forward::Forward;
use crate::frame::{Block, FrameState, Grid, Mv, Node, SB4, TileRect, TileState};
use crate::inter::Reference;
use crate::motion::{self, Spot};
use crate::parallel;
use crate::plane::{Band, Plane};
use crate::preset::Effort;
use crate::quant::Quantizer;
use crate::search::Search;
use crate::search::retry::Retry;

use super::tiled::Searched;
use super::wavefront::Wave;

/// A superblock searched apart: its partition, its samples, its part of the grid, and the
/// blocks to try again as intra blocks.
type Cell = (Node, [Plane; 3], Grid, Vec<Retry>);

/// What searching a frame's superblocks apart needs.
pub(super) struct Apart<'a> {
    pub(super) forward: &'a Forward,
    pub(super) coefficients: bool,
    pub(super) reference: &'a Reference<'a>,
    pub(super) effort: Effort,
}

impl Apart<'_> {
    /// Searches and reconstructs every superblock of `tiles` into `frame`, on up to
    /// `threads` threads; gives each tile's superblocks in coding order.
    pub(super) fn search(
        &self,
        frame: &mut FrameState,
        tiles: &[TileRect],
        threads: usize,
    ) -> Vec<Searched> {
        let places: Vec<(usize, usize, usize)> = tiles
            .iter()
            .enumerate()
            .flat_map(|(t, tile)| {
                let rows = (tile.row_start..tile.row_end).step_by(SB4);
                rows.flat_map(move |r| {
                    let columns = (tile.col_start..tile.col_end).step_by(SB4);
                    columns.map(move |c| (t, r, c))
                })
            })
            .collect();
        let across = frame.mi_cols.div_ceil(SB4);
        let down = frame.mi_rows.div_ceil(SB4);
        // Each superblock's scout is found by the first thread to ask for it: the thread
        // searching it or one searching a superblock beside it.
        let scouts: Vec<OnceLock<Mv>> = (0..across * down).map(|_| OnceLock::new()).collect();
        // The reconstruction is taken out of the frame while its superblocks are searched,
        // which read none of it, so that each puts its samples into its row's band itself.
        let mut recon = std::mem::take(&mut frame.recon);
        let cells = {
            let frame = &*frame;
            let mut rows: Vec<Vec<Mutex<Band<'_>>>> = (0..down).map(|_| Vec::new()).collect();
            for (plane, p) in recon.iter_mut().enumerate() {
                let tall = 64 >> usize::from(plane > 0);
                let bands = p.bands_mut(tall, tall);
                for (row, band) in rows.iter_mut().zip(bands) {
                    row.push(Mutex::new(band));
                }
            }
            let scout = |i: usize, j: usize| {
                let found = scouts.get(i * across + j)?;
                let [luma, ..] = &frame.source;
                Some(*found.get_or_init(|| self.scout(frame, luma, i * SB4, j * SB4)))
            };
            parallel::map(places.len(), threads, |i| {
                let (t, r, c) = places.get(i).copied().unwrap_or_default();
                let tile = tiles.get(t).copied().unwrap_or_default();
                let starts = beside(scout, (down, across), (r / SB4, c / SB4));
                let (node, samples, grid, again) =
                    self.cell(frame.cell(tile, r, c), (r, c), &starts);
                let bands = rows.get(r / SB4).map_or(&[][..], Vec::as_slice);
                let mut put = true;
                for (band, src) in bands.iter().zip(&samples) {
                    match band.lock() {
                        Ok(mut band) => src.copy_into(&mut *band, 0),
                        Err(_) => put = false,
                    }
                }
                // Samples that couldn't be put into their band are handed back instead.
                (node, (!put).then_some(samples), grid, again)
            })
        };
        frame.recon = recon;
        let mut out: Vec<Searched> = tiles.iter().map(|_| Vec::new()).collect();
        let mut retries = Vec::with_capacity(cells.len());
        for (&(t, r, c), (node, samples, grid, again)) in places.iter().zip(cells) {
            for (dst, src) in frame.recon.iter_mut().zip(samples.iter().flatten()) {
                src.copy_into(dst, 0);
            }
            frame.grid.merge(&grid, 0);
            if let Some(list) = out.get_mut(t) {
                list.push((r, c, node));
            }
            retries.push(again);
        }
        if retries.iter().any(|list| !list.is_empty()) {
            self.retry(frame, tiles, threads, (&mut out, &retries));
        }
        out
    }

    /// A vector for the superblock at `r`, `c` of `source`, the picture's luma plane or a
    /// window of it that holds the superblock, from the coarse search.
    pub(super) fn scout(&self, frame: &FrameState, source: &Plane, r: usize, c: usize) -> Mv {
        let spot = Spot {
            x: c * 4,
            y: r * 4,
            n: 64,
            frame: (frame.width, frame.height),
        };
        if let Some(coarse) = self.reference.coarse() {
            let reach = crate::search::REACH;
            return coarse.superblock(source, (c * 4, r * 4), frame.bit_depth, reach);
        }
        let quantizer = Quantizer::new(frame.bit_depth, frame.qindex);
        // A sixteenth of the quantizer's step a sample, over the 256 samples measured.
        let enough = (quantizer.ac() as u64 / 8).max(1) * 16;
        motion::scout(self.reference, source, &spot, enough)
    }

    /// The superblock at `at`, searched on its own in `state` ([`FrameState::cell`]'s) from
    /// the vectors `scouts`.
    pub(super) fn cell(&self, state: TileState<'_>, at: (usize, usize), scouts: &[Mv]) -> Cell {
        let mut search =
            Search::new(state, self.forward, self.coefficients, None).with_effort(self.effort);
        let (node, retries) = search.fast_superblock(at.0, at.1, self.reference, scouts);
        let state = search.finish();
        (node, state.recon, state.grid, retries)
    }

    /// A search in the band `state` of a superblock row, for the row's blocks to try again.
    pub(super) fn again<'s>(&'s self, state: TileState<'s>) -> Search<'s> {
        let reference = Some(self.reference);
        Search::new(state, self.forward, self.coefficients, reference).with_effort(self.effort)
    }

    /// Tries the blocks `retries` lists for each superblock as intra blocks, row by row as a
    /// wavefront, and puts those kept into `frame` and `searched`. A row that couldn't finish
    /// keeps its inter blocks, as do the rows after it in its tile.
    fn retry(
        &self,
        frame: &mut FrameState,
        tiles: &[TileRect],
        threads: usize,
        (searched, retries): (&mut [Searched], &[Vec<Retry>]),
    ) {
        let wave = Wave {
            frame,
            forward: self.forward,
            coefficients: self.coefficients,
            reference: Some(self.reference),
            effort: self.effort,
        };
        // Where each tile's superblocks start in `retries`.
        let mut firsts = Vec::with_capacity(tiles.len());
        let mut count = 0;
        for tile in searched.iter() {
            firsts.push(count);
            count += tile.len();
        }
        let tried = wave.over(tiles, threads, |_, tile, r, edges| {
            let t = tiles.iter().position(|other| *other == tile)?;
            let across = (tile.col_end - tile.col_start).div_ceil(SB4);
            let first = ((r - tile.row_start) / SB4) * across;
            let nodes = searched.get(t)?.get(first..first + across)?;
            let first = firsts.get(t)? + first;
            let again = retries.get(first..first + across)?;
            let busy = again.iter().any(|list| !list.is_empty());
            let band = band(wave.frame, tile, r, busy);
            let mut kept = Vec::new();
            let state = wave.row_with(tile, r, edges, band, |search, c| {
                let j = (c - tile.col_start) / SB4;
                if let (Some((_, _, node)), Some(list)) = (nodes.get(j), again.get(j))
                    && !list.is_empty()
                {
                    search.retry_superblock((r, c), node, list, &mut kept);
                }
            })?;
            Some((r, state.recon, kept))
        });
        for (t, row) in tried {
            let (Some((r, recon, kept)), Some(tile)) = (row, tiles.get(t)) else {
                continue;
            };
            if kept.is_empty() {
                continue;
            }
            for (plane, (dst, src)) in frame.recon.iter_mut().zip(&recon).enumerate() {
                src.copy_into(dst, (r * 4) >> usize::from(plane > 0));
            }
            let across = (tile.col_end - tile.col_start).div_ceil(SB4);
            for block in kept {
                frame.grid.store(&block);
                let at = ((r - tile.row_start) / SB4) * across + (block.c - tile.col_start) / SB4;
                if let Some((r, c, node)) = searched.get_mut(t).and_then(|s| s.get_mut(at)) {
                    put(node, block, (*r, *c, 4));
                }
            }
        }
    }
}

/// The scouts' vectors for the superblock at row `i`, column `j` of superblocks, `across` to
/// a row: its own, then those of the superblocks left, above, right and below, without
/// repeats.
fn around(scouts: &[Mv], across: usize, i: usize, j: usize) -> Vec<Mv> {
    let at = |i: Option<usize>, j: Option<usize>| {
        let (i, j) = (i?, j.filter(|&j| j < across)?);
        scouts.get(i * across + j).copied()
    };
    let places = [
        at(Some(i), Some(j)),
        at(Some(i), j.checked_sub(1)),
        at(i.checked_sub(1), Some(j)),
        at(Some(i), Some(j + 1)),
        at(Some(i + 1), Some(j)),
    ];
    let mut out: Vec<Mv> = Vec::with_capacity(places.len());
    for mv in places.into_iter().flatten() {
        if !out.contains(&mv) {
            out.push(mv);
        }
    }
    out
}

/// [`around`] for the superblock at row `i`, column `j` of `down` rows of `across`
/// superblocks, with `scout` giving the vector of the superblock at a row and column.
pub(super) fn beside(
    scout: impl Fn(usize, usize) -> Option<Mv>,
    (down, across): (usize, usize),
    (i, j): (usize, usize),
) -> Vec<Mv> {
    // The superblock and those beside it as three rows of three, a superblock the frame
    // lacks standing as a repeat of the middle one, which is left out.
    let own = scout(i, j).unwrap_or_default();
    let mut nine = [own; 9];
    let at = |i: Option<usize>, j: Option<usize>| {
        scout(i.filter(|&i| i < down)?, j.filter(|&j| j < across)?)
    };
    let places = [
        (3, at(Some(i), j.checked_sub(1))),
        (1, at(i.checked_sub(1), Some(j))),
        (5, at(Some(i), Some(j + 1))),
        (7, at(Some(i + 1), Some(j))),
    ];
    for (k, mv) in places {
        if let (Some(slot), Some(mv)) = (nine.get_mut(k), mv) {
            *slot = mv;
        }
    }
    around(&nine, 3, 1, 1)
}

/// The band of the superblock row at `r` of `tile` holding the frame's reconstruction of it:
/// all of it if `whole`, else its last sample row, which is all the row after reads.
fn band(frame: &FrameState, tile: TileRect, r: usize, whole: bool) -> TileState<'_> {
    let mut band = frame.band(tile, r);
    for (plane, (dst, src)) in band.recon.iter_mut().zip(&frame.recon).enumerate() {
        let sub = usize::from(plane > 0);
        let (x, w) = ((tile.col_start * 4) >> sub, dst.width());
        let (top, rows) = ((r * 4) >> sub, 64 >> sub);
        let from = if whole { top } else { top + rows - 1 };
        for y in from..top + rows {
            let line = src.row(x, y, w);
            let into = dst.row_mut(x, y, w);
            let n = into.len().min(line.len());
            if let (Some(into), Some(line)) = (into.get_mut(..n), line.get(..n)) {
                into.copy_from_slice(line);
            }
        }
    }
    band
}

/// Puts `block` in place of the block at its position under `node`, the square of
/// `1 << bsl` 4 × 4 blocks at `r`, `c`.
pub(super) fn put(node: &mut Node, block: Block, (r, c, bsl): (usize, usize, u32)) {
    match node {
        Node::Block(old) => **old = block,
        Node::Split(quarters) => {
            let half = 1usize << (bsl - 1);
            let (down, right) = (block.r >= r + half, block.c >= c + half);
            if let Some(quarter) = quarters.get_mut(usize::from(down) * 2 + usize::from(right)) {
                let at = (r + usize::from(down) * half, c + usize::from(right) * half);
                put(quarter, block, (at.0, at.1, bsl - 1));
            }
        }
        Node::Outside => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{around, put};
    use crate::frame::{Block, Node};

    #[test]
    fn a_superblock_starts_from_its_own_scout_then_those_around_it() {
        // Three superblocks across, two down.
        let scouts = [[0, 0], [8, 0], [16, 0], [0, 8], [8, 8], [8, 0]];
        assert_eq!(around(&scouts, 3, 0, 0), [[0, 0], [8, 0], [0, 8]]);
        // Own, left, above, right; below there is none, and a repeat is left out.
        assert_eq!(around(&scouts, 3, 1, 1), [[8, 8], [0, 8], [8, 0]]);
        assert_eq!(around(&scouts, 3, 0, 2), [[16, 0], [8, 0]]);
    }

    #[test]
    fn a_block_is_put_where_it_lies_in_the_partition() {
        let leaf = |r, c, bsl| {
            Node::Block(Box::new(Block {
                r,
                c,
                bsl,
                ..Block::default()
            }))
        };
        // The superblock at 16, 32: its second quarter split again.
        let inner = Node::Split(Box::new([
            leaf(16, 40, 2),
            leaf(16, 44, 2),
            leaf(20, 40, 2),
            leaf(20, 44, 2),
        ]));
        let quarters = [leaf(16, 32, 3), inner, leaf(24, 32, 3), leaf(24, 40, 3)];
        let mut node = Node::Split(Box::new(quarters));
        let intra = Block {
            r: 20,
            c: 40,
            bsl: 2,
            y_mode: 9,
            ..Block::default()
        };
        put(&mut node, intra, (16, 32, 4));
        let mut modes = Vec::new();
        fn leaves(node: &Node, out: &mut Vec<(usize, usize, u8)>) {
            match node {
                Node::Block(b) => out.push((b.r, b.c, b.y_mode)),
                Node::Split(quarters) => quarters.iter().for_each(|q| leaves(q, out)),
                Node::Outside => {}
            }
        }
        leaves(&node, &mut modes);
        let changed: Vec<_> = modes.iter().filter(|m| m.2 != 0).collect();
        assert_eq!(changed, [&(20, 40, 9)]);
        assert_eq!(modes.len(), 7);
    }
}
