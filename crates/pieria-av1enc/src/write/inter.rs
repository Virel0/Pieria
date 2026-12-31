//! `inter_frame_mode_info( )` (5.11.18) after `skip`: `is_inter`, then an intra block's modes
//! (5.11.22) or an inter block's reference frame, mode, stack index and motion vector
//! (5.11.23 to 5.11.26), with no segmentation, delta quantizers, skip mode, motion modes or
//! switchable filters to code. The reference frames, and the mode and vectors of a block
//! with two, are in `refs`.

use pieria_core::Error;

use super::TileWriter;
use crate::cdf::at;
use crate::ec::Sink;
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Block, Entry, Inter, inter_mode};
use crate::mvcode;
use crate::mvstack;
use crate::tables::SIZE_GROUP;

impl<W: Sink> TileWriter<'_, W> {
    /// The rest of `inter_frame_mode_info( )` for block `b`.
    pub(super) fn inter_frame_mode_info(&mut self, b: &Block) -> Result<(), Error> {
        let above = (b.r > self.tile.row_start).then(|| self.grid.entry(b.r - 1, b.c));
        let left = (b.c > self.tile.col_start).then(|| self.grid.entry(b.r, b.c - 1));
        // is_inter, in the context of 8.3.2: an unavailable neighbour counts as neither.
        let intra = |e: Option<Entry>| e.is_some_and(|e| !e.inter);
        let ctx = match (above, left) {
            (Some(_), Some(_)) if intra(above) && intra(left) => 3,
            (Some(_), Some(_)) => usize::from(intra(above) || intra(left)),
            (Some(_), None) => 2 * usize::from(intra(above)),
            (None, Some(_)) => 2 * usize::from(intra(left)),
            (None, None) => 0,
        };
        let cdf = at(&mut self.cdfs.inter.is_inter, ctx, 3)?;
        self.w.symbol(usize::from(b.inter.is_some()), cdf);
        match b.inter {
            Some(inter) => self.inter_block(b, inter, [above, left]),
            None => {
                // y_mode: intra blocks of inter frames use YModeCdf by size (MiSize 3 · bsl).
                let group = SIZE_GROUP.get(3 * b.bsl as usize).copied().unwrap_or(0);
                let cdf = at(&mut self.cdfs.inter.y_mode, usize::from(group), 14)?;
                self.w.symbol(usize::from(b.y_mode), cdf);
                self.chroma_modes(b)
            }
        }
    }

    /// `inter_block_mode_info( )` of block `b`, predicted as `inter`, whose neighbours above
    /// and to the left are `neighbours`.
    fn inter_block(
        &mut self,
        b: &Block,
        inter: Inter,
        _neighbours: [Option<Entry>; 2],
    ) -> Result<(), Error> {
        let refs = b.second.refs;
        self.ref_frames(b, refs)?;
        let stack = mvstack::find_for(
            self.grid,
            (|r, c| self.written(r, c), |r, c| self.coded_new(r, c)),
            self.tile,
            (b.r, b.c, b.bsl),
            (refs, ALLOW_HIGH_PRECISION_MV),
        );
        let mismatch = Error::Invalid {
            at: 0,
            what: "AV1 encoder: an inter block the motion vector stack can't code",
        };
        // A block searched without its mode takes the one that codes its vector here.
        let inter = if inter.mode == inter_mode::ANY {
            let inter = match refs.compound() {
                true => stack.code_pair(inter.mv, b.second.mv, ALLOW_HIGH_PRECISION_MV),
                false => stack.code(inter.mv, ALLOW_HIGH_PRECISION_MV),
            };
            let inter = inter.ok_or(mismatch.clone())?;
            if inter_mode::has_new(inter.mode) {
                self.mark_new(b);
            }
            inter
        } else {
            inter
        };
        if refs.compound() {
            return self.compound_block(inter, b.second.mv, &stack);
        }
        let k = &mut self.cdfs.inter;
        let new = inter.mode == inter_mode::NEWMV;
        self.w
            .symbol(usize::from(!new), at(&mut k.new_mv, stack.new_ctx, 3)?);
        if !new {
            let global = inter.mode == inter_mode::GLOBALMV;
            let cdf = at(&mut k.zero_mv, stack.zero_ctx, 3)?;
            self.w.symbol(usize::from(!global), cdf);
            if !global {
                let near = inter.mode == inter_mode::NEARMV;
                let cdf = at(&mut k.ref_mv, stack.ref_ctx, 3)?;
                self.w.symbol(usize::from(near), cdf);
            }
        }
        // drl_mode: each says whether RefMvIdx goes past the entry idx.
        let first = match inter.mode {
            inter_mode::NEWMV => Some(0),
            inter_mode::NEARMV => Some(1),
            _ => None,
        };
        let mut idx_coded = first.unwrap_or(0);
        if let Some(first) = first {
            for idx in first..first + 2 {
                if stack.found > idx + 1 {
                    let more = inter.ref_mv_idx > idx;
                    let cdf = at(&mut k.drl_mode, stack.drl_ctx(idx), 3)?;
                    self.w.symbol(usize::from(more), cdf);
                    idx_coded = idx + usize::from(more);
                    if !more {
                        break;
                    }
                }
            }
        }
        if first.is_some() && idx_coded != inter.ref_mv_idx {
            return Err(mismatch);
        }
        // assign_mv( 0 ), whose result is_mv_valid (6.10.25) must accept.
        if inter.mv.iter().any(|v| v.abs() >= 1 << 14) {
            return Err(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a motion vector past the specification's range",
            });
        }
        let pred = stack.pred(inter.mode, inter.ref_mv_idx);
        if new {
            let diff = [inter.mv[0] - pred[0], inter.mv[1] - pred[1]];
            mvcode::write(&mut self.w, &mut k.mv, diff, ALLOW_HIGH_PRECISION_MV)
        } else if pred == inter.mv {
            Ok(())
        } else {
            Err(mismatch)
        }
    }
}

impl<W: Sink> TileWriter<'_, W> {
    /// Whether block `b` is written in skip mode: it has no residual and predicts from
    /// both frames with the vectors of the stack's first entry.
    pub(super) fn in_skip_mode(&self, b: &Block) -> bool {
        let Some(inter) = b.inter else {
            return false;
        };
        if !b.skip || !b.second.refs.compound() || inter.mode != inter_mode::ANY {
            return false;
        }
        let stack = mvstack::find_for(
            self.grid,
            (|r, c| self.written(r, c), |r, c| self.coded_new(r, c)),
            self.tile,
            (b.r, b.c, b.bsl),
            (b.second.refs, ALLOW_HIGH_PRECISION_MV),
        );
        (stack.mv(0), stack.second(0)) == (inter.mv, b.second.mv)
    }

    /// Whether the 4 × 4 block at `r`, `c` was written in skip mode.
    pub(super) fn skip_moded(&self, r: usize, c: usize) -> bool {
        let t = self.tile;
        let w = t.col_end - t.col_start;
        t.inside(r as isize, c as isize)
            && r >= self.new_top()
            && self
                .skip_modes
                .get((r - self.new_top()) * w + c - t.col_start)
                .copied()
                .unwrap_or(false)
    }

    /// `skip_modes`, with room for every row it holds.
    pub(super) fn skip_modes_mut(&mut self) -> &mut Vec<bool> {
        if self.skip_modes.is_empty() {
            let across = self.tile.col_end - self.tile.col_start;
            self.skip_modes = vec![false; across * (self.rows.end - self.new_top())];
        }
        &mut self.skip_modes
    }

    /// Records that block `b` is written in skip mode.
    pub(super) fn mark_skip_mode(&mut self, b: &Block) {
        let t = self.tile;
        let (w, n) = (t.col_end - t.col_start, 1usize << b.bsl);
        let top = self.new_top();
        let flags = self.skip_modes_mut();
        for row in b.r..(b.r + n).min(t.row_end) {
            let from = (row - top) * w + b.c - t.col_start;
            let flags = flags.iter_mut().skip(from);
            flags.take(n.min(t.col_end - b.c)).for_each(|f| *f = true);
        }
    }
}

#[cfg(test)]
mod tests;
