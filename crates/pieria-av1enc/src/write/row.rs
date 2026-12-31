//! Writing a tile a superblock row at a time, each row on its own, so that a tile's symbols
//! are found on several threads (`crate::ec::tokens`).
//!
//! A row reads three things the rows before it leave. The above contexts of the
//! coefficients and the blocks written as `NEWMV` come from the row just before, which
//! hands them on superblock by superblock ([`Below`]): a superblock needs them from the one
//! above it and, for the motion vector stack, the one above and to the right, as in the
//! search's wavefront. The loop restoration references run through the whole tile in coding
//! order, but they depend on the units alone, so they are worked out for every row first
//! ([`restoration_refs`]). Everything else a row reads of the rows above is in the frame's
//! grid.

use std::ops::Range;

use super::TileWriter;
use crate::cdf::Cdfs;
use crate::coeffs::Frame;
use crate::deblock::Area;
use crate::ec::tokens::Tokens;
use crate::frame::{Grid, ROWS_ABOVE, SB4, TileRect};
use crate::restore::code::{Refs, coefficients};
use crate::restore::{Restoration, kind, units_of_superblock};

/// What a superblock row leaves for the row after it, across the tile.
#[derive(Debug, Clone)]
pub(crate) struct Below {
    /// Each plane's above contexts under the row: the levels, then the DC signs.
    contexts: [[Vec<u8>; 2]; 3],
    /// Which 4 × 4 blocks of the row's last [`ROWS_ABOVE`] rows were written as `NEWMV`.
    new_mvs: Vec<bool>,
    /// Which 4 × 4 blocks of the row's last row were written in skip mode.
    skip_modes: Vec<bool>,
}

impl Below {
    /// What a row of `tile` leaves, before any of its superblocks is written.
    pub(crate) fn new(tile: TileRect) -> Self {
        let across = (tile.col_end - tile.col_start).div_ceil(SB4) * SB4;
        Self {
            contexts: std::array::from_fn(|plane| {
                let n = across >> plane.min(1);
                [vec![0; n], vec![0; n]]
            }),
            new_mvs: vec![false; (tile.col_end - tile.col_start) * ROWS_ABOVE],
            skip_modes: vec![false; tile.col_end - tile.col_start],
        }
    }
}

/// `RefLrWiener` and `RefSgrXqd` of each plane at the start of each superblock row of
/// `tile`, in a frame of `area` whose units are `lr`'s.
pub(crate) fn restoration_refs(lr: &Restoration, area: Area, tile: TileRect) -> Vec<[Refs; 3]> {
    let mut refs: [Refs; 3] = Default::default();
    let mut starts = Vec::new();
    for r in (tile.row_start..tile.row_end).step_by(SB4) {
        starts.push(refs);
        for c in (tile.col_start..tile.col_end).step_by(SB4) {
            for (plane, (&frame_kind, refs)) in lr.kind.iter().zip(&mut refs).enumerate() {
                if frame_kind == kind::NONE {
                    continue;
                }
                for (row, col) in units_of_superblock(lr.unit_size(plane), area, plane, r, c) {
                    // Only the references matter here: the bits are counted and dropped.
                    coefficients(&mut 0u32, lr.unit(plane, area, row, col), plane > 0, refs);
                }
            }
        }
    }
    starts
}

impl<'a> TileWriter<'a, Tokens> {
    /// A writer for the superblock row of `tile` that starts at 4 × 4 block row `top`, whose
    /// blocks `grid` describes, of an inter frame if `inter`. `places` are
    /// [`Cdfs::places`], and `refs` the row's of [`restoration_refs`].
    pub(crate) fn of_row(
        grid: &'a Grid,
        frame: Frame,
        (tile, top): (TileRect, usize),
        (places, refs): (Cdfs, [Refs; 3]),
        inter: bool,
    ) -> Self {
        let rows = top..(top + SB4).min(tile.row_end);
        let tokens = Tokens::default();
        let mut writer = Self::over(grid, frame, (tile, rows), (tokens, places), inter);
        writer.lr_refs = refs;
        writer
    }

    /// Takes what the row before left under its superblocks `columns`, counted from the
    /// tile's first.
    pub(crate) fn take(&mut self, above: &Below, columns: Range<usize>) {
        let tile = self.tile;
        for (plane, [levels, dcs]) in above.contexts.iter().enumerate() {
            let sub = plane.min(1);
            let from = (columns.start * SB4) >> sub;
            let to = ((columns.end * SB4) >> sub).min(levels.len());
            if let (Some(levels), Some(dcs)) = (levels.get(from..to), dcs.get(from..to)) {
                let x4 = (tile.col_start >> sub) + from;
                self.ctx.set_above(plane, x4, [levels, dcs]);
            }
        }
        let across = tile.col_end - tile.col_start;
        let (from, to) = (columns.start * SB4, (columns.end * SB4).min(across));
        // The rows above this one that `new_mvs` holds are the row before's last.
        if self.rows.start - self.new_top() != ROWS_ABOVE {
            return;
        }
        // Skip mode's context reads the row just above alone.
        let last = (ROWS_ABOVE - 1) * across;
        for (j, _) in above
            .skip_modes
            .iter()
            .enumerate()
            .take(to)
            .skip(from)
            .filter(|f| *f.1)
        {
            if let Some(flag) = self.skip_modes_mut().get_mut(last + j) {
                *flag = true;
            }
        }
        for (i, line) in above.new_mvs.chunks(across.max(1)).enumerate() {
            for (j, _) in line.iter().enumerate().take(to).skip(from).filter(|f| *f.1) {
                if let Some(flag) = self.new_mvs_mut().get_mut(i * across + j) {
                    *flag = true;
                }
            }
        }
    }

    /// Leaves in `below` what the row after reads of the superblock at column `c`, now
    /// written.
    pub(crate) fn give(&self, below: &mut Below, c: usize) {
        let tile = self.tile;
        for (plane, [levels, dcs]) in below.contexts.iter_mut().enumerate() {
            let sub = plane.min(1);
            let [from_levels, from_dcs] = self.ctx.above(plane, c >> sub, SB4 >> sub);
            let at = (c - tile.col_start) >> sub;
            for (into, from) in [(levels, from_levels), (dcs, from_dcs)] {
                if let Some(into) = into.get_mut(at..at + from.len()) {
                    into.copy_from_slice(from);
                }
            }
        }
        let across = tile.col_end - tile.col_start;
        let bottom = self.rows.start + SB4 - 1;
        for col in c..(c + SB4).min(tile.col_end) {
            if let Some(flag) = below.skip_modes.get_mut(col - tile.col_start) {
                *flag = self.skip_moded(bottom, col);
            }
        }
        if self.new_mvs.is_empty() {
            return;
        }
        let first = self.rows.start + SB4 - ROWS_ABOVE;
        for (i, line) in below.new_mvs.chunks_mut(across.max(1)).enumerate() {
            let row = first + i;
            for col in c..(c + SB4).min(tile.col_end) {
                if let Some(flag) = line.get_mut(col - tile.col_start) {
                    *flag = self.coded_new(row, col);
                }
            }
        }
    }

    /// The row's symbols.
    pub(crate) fn into_tokens(self) -> Tokens {
        self.w
    }
}

#[cfg(test)]
mod tests;
