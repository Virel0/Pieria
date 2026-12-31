//! The blocks of a tile's superblock row that its search asked to be tried again as intra
//! blocks, which read the samples around them: a superblock at a time, each after the one
//! above and to its right in the row before.

use std::sync::{Condvar, Mutex, RwLock};

use super::{Cell, Hand};
use crate::encoder::apart::put;
use crate::frame::{Block, ROWS_ABOVE, SB4, TileRect};
use crate::plane::Samples;
use crate::search::Search;

/// How many superblocks of a tile's row are past trying again, and whether the row stopped
/// before all were; with the condition the row after waits on.
pub(super) type Passed = (Mutex<(usize, bool)>, Condvar);

/// Marks a row stopped if it is dropped before it is finished, so the row after stops
/// waiting.
pub(super) struct Passing<'a> {
    pub(super) row: &'a Passed,
    pub(super) finished: bool,
}

impl Passing<'_> {
    /// Says that the row's first `count` superblocks are past.
    pub(super) fn reach(&self, count: usize) {
        if let Ok(mut passed) = self.row.0.lock() {
            passed.0 = count;
        }
        self.row.1.notify_all();
    }
}

impl Drop for Passing<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut passed) = self.row.0.lock() {
                passed.1 = true;
            }
            self.row.1.notify_all();
        }
    }
}

impl Hand<'_> {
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
        let flow = self.flow;
        let bands = self.recon.get(r / SB4)?;
        let columns: Vec<usize> = (tile.col_start..tile.col_end).step_by(SB4).collect();
        let mut state = flow.frame.band(tile, r);
        let source = flow.source.row(tile, r);
        state.source = &source;
        for (window, band) in state.recon.iter_mut().zip(bands) {
            window.copy_held(&*band.band.read().ok()?);
        }
        for &c in &columns {
            let cell = self.cell(r, c)?.read().ok()?;
            state.grid.merge(&cell.as_ref()?.grid, r);
        }
        let mut search = flow.apart.again(state);
        let mut kept = Vec::new();
        let mut taken = 0;
        for (j, &c) in columns.iter().enumerate() {
            let cell = self.cell(r, c)?;
            let held = cell.read().ok()?;
            let Cell { node, again, .. } = held.as_ref()?;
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
                for (plane, (window, band)) in state.recon.iter().zip(bands).enumerate() {
                    let (x, w) = ((c * 4) >> plane.min(1), 64 >> plane.min(1));
                    window.copy_columns(&mut *band.band.write().ok()?, x, w);
                }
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
        for (plane, band) in self.recon.get(r / SB4 - 1)?.iter().enumerate() {
            let (sub, band) = (plane.min(1), band.band.read().ok()?);
            let y = ((r * 4) >> sub) - 1;
            for &c in columns {
                let line = band.row((c * 4) >> sub, y, 64 >> sub);
                let into = state.recon.get_mut(plane)?;
                let into = into.row_mut((c * 4) >> sub, y, line.len());
                into.copy_from_slice(line.get(..into.len())?);
            }
        }
        for &c in columns {
            let above = self.cell(r - SB4, c)?.read().ok()?;
            state.grid.merge(&above.as_ref()?.grid, r - ROWS_ABOVE);
        }
        Some(())
    }
}

/// Puts the blocks `kept` as intra blocks in place of those of the superblock `cell`, at
/// 4 × 4 block `at`.
pub(super) fn keep(
    cell: &RwLock<Option<Cell>>,
    kept: &mut Vec<Block>,
    at: (usize, usize),
) -> Option<()> {
    let mut cell = cell.write().ok()?;
    let cell = cell.as_mut()?;
    for block in kept.drain(..) {
        cell.grid.store(&block);
        put(cell.node.as_mut()?, block, (at.0, at.1, 4));
    }
    Some(())
}

/// How far `row` is once `needed` of its superblocks are past; none if it stopped first.
pub(super) fn wait(row: &Passed, needed: usize) -> Option<(usize, bool)> {
    let passed = row.0.lock().ok()?;
    let passed = row.1.wait_while(passed, |p| p.0 < needed && !p.1).ok()?;
    (!passed.1).then_some(*passed)
}
