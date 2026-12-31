//! `read_ref_frames( )` (5.11.25) and the mode and vectors of a block with two reference
//! frames (5.11.23, 5.11.26), with the contexts of 8.3.2, in frames whose blocks predict from
//! `LAST_FRAME`, from `BWDREF_FRAME` or from both.

use pieria_av1_tables::COMPOUND_MODE_CTX_MAP;
use pieria_core::Error;

use super::TileWriter;
use crate::cdf::at;
use crate::ec::Sink;
use crate::frame::second::BWDREF;
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Block, Inter, Mv, Refs, inter_mode};
use crate::mvcode;
use crate::mvstack::Stack;

/// `RefFrame` of the blocks above and to the left, where there is one.
#[derive(Clone, Copy)]
struct Around {
    above: Option<[i8; 2]>,
    left: Option<[i8; 2]>,
}

/// `ref_count_ctx( counts0, counts1 )`.
fn count_ctx(a: usize, b: usize) -> usize {
    match a.cmp(&b) {
        std::cmp::Ordering::Less => 0,
        std::cmp::Ordering::Equal => 1,
        std::cmp::Ordering::Greater => 2,
    }
}

/// Whether a block of `frames` is intra, and whether it has one reference frame at most.
fn intra(frames: [i8; 2]) -> bool {
    frames[0] <= 0
}
fn single(frames: [i8; 2]) -> bool {
    frames[1] <= 0
}
/// `check_backward( refFrame )`.
fn backward(frame: i8) -> bool {
    frame >= BWDREF
}

impl Around {
    /// `count_refs` summed over the frames from `from` to `to`.
    fn count(&self, from: i8, to: i8) -> usize {
        let sides = self.above.iter().chain(&self.left);
        let frames = sides.flat_map(|frames| frames.iter());
        frames.filter(|f| (from..=to).contains(f)).count()
    }

    /// The contexts of `single_ref_p1`, of `comp_ref` and `single_ref_p3`, of `comp_ref_p1`
    /// and `single_ref_p4`, of `comp_bwdref` and `single_ref_p2`, and of `comp_bwdref_p1`
    /// and `single_ref_p6`.
    fn sides(&self) -> usize {
        count_ctx(self.count(1, 4), self.count(5, 7))
    }
    fn last12(&self) -> usize {
        count_ctx(self.count(1, 2), self.count(3, 4))
    }
    fn last(&self) -> usize {
        count_ctx(self.count(1, 1), self.count(2, 2))
    }
    fn bwd_alt(&self) -> usize {
        count_ctx(self.count(5, 6), self.count(7, 7))
    }
    fn bwd(&self) -> usize {
        count_ctx(self.count(5, 5), self.count(6, 6))
    }

    /// The context of `comp_mode`.
    fn comp_mode(&self) -> usize {
        match (self.above, self.left) {
            (Some(a), Some(l)) => match (single(a), single(l)) {
                (true, true) => usize::from(backward(a[0]) ^ backward(l[0])),
                (true, false) => 2 + usize::from(backward(a[0]) || intra(a)),
                (false, true) => 2 + usize::from(backward(l[0]) || intra(l)),
                (false, false) => 4,
            },
            (Some(one), None) | (None, Some(one)) if single(one) => usize::from(backward(one[0])),
            (None, None) => 1,
            _ => 3,
        }
    }

    /// The context of `comp_ref_type`, where no block has two reference frames on one side.
    fn comp_ref_type(&self) -> usize {
        let both = |f: Option<[i8; 2]>| f.is_some_and(|f| !intra(f) && !single(f));
        let (above, left) = (both(self.above), both(self.left));
        match (self.above, self.left) {
            (Some(a), Some(l)) if !intra(a) && !intra(l) => match (above, left) {
                (false, false) => 1 + 2 * usize::from(backward(a[0]) == backward(l[0])),
                (true, true) => 0,
                _ => 1,
            },
            (Some(_), Some(_)) => 2 - usize::from(above || left),
            _ if above || left => 0,
            _ => 2,
        }
    }
}

impl<W: Sink> TileWriter<'_, W> {
    /// `read_ref_frames( )` of block `b`, which predicts from `refs`.
    pub(super) fn ref_frames(&mut self, b: &Block, refs: Refs) -> Result<(), Error> {
        let frames = |r: usize, c: usize| self.grid.frames(r, c);
        let around = Around {
            above: (b.r > self.tile.row_start).then(|| frames(b.r - 1, b.c)),
            left: (b.c > self.tile.col_start).then(|| frames(b.r, b.c - 1)),
        };
        let k = &mut self.cdfs.inter;
        if self.two {
            let cdf = at(&mut k.comp_mode, around.comp_mode(), 3)?;
            self.w.symbol(usize::from(refs.compound()), cdf);
        }
        if refs.compound() {
            // BIDIR_COMP_REFERENCE, then comp_ref and comp_ref_p1 0 for LAST_FRAME, and
            // comp_bwdref and comp_bwdref_p1 0 for BWDREF_FRAME.
            let cdf = at(&mut k.comp_ref_type, around.comp_ref_type(), 3)?;
            self.w.symbol(1, cdf);
            for index in [around.last12() * 3, around.last() * 3 + 1] {
                self.w.symbol(0, at(&mut k.comp_ref, index, 3)?);
            }
            for index in [around.bwd_alt() * 2, around.bwd() * 2 + 1] {
                self.w.symbol(0, at(&mut k.comp_bwd_ref, index, 3)?);
            }
            return Ok(());
        }
        // single_ref_p1, then p3 and p4 0 for LAST_FRAME, or p2 and p6 0 for BWDREF_FRAME.
        let back = refs == Refs::Back;
        let cdf = at(&mut k.single_ref, around.sides() * 6, 3)?;
        self.w.symbol(usize::from(back), cdf);
        let rest = match back {
            true => [around.bwd_alt() * 6 + 1, around.bwd() * 6 + 5],
            false => [around.last12() * 6 + 2, around.last() * 6 + 3],
        };
        for index in rest {
            self.w.symbol(0, at(&mut k.single_ref, index, 3)?);
        }
        Ok(())
    }

    /// The mode, stack index and vectors of block `b`, which predicts from both reference
    /// frames as `inter` says, with the vector `second` into `BWDREF_FRAME`.
    pub(super) fn compound_block(
        &mut self,
        inter: Inter,
        second: Mv,
        stack: &Stack,
    ) -> Result<(), Error> {
        let mismatch = Error::Invalid {
            at: 0,
            what: "AV1 encoder: a block of two vectors the motion vector stack can't code",
        };
        let k = &mut self.cdfs.inter;
        let map = (stack.ref_ctx >> 1) * 5 + stack.new_ctx.min(4);
        let ctx = COMPOUND_MODE_CTX_MAP.get(map).copied().unwrap_or(0);
        let symbol = usize::from(inter.mode.saturating_sub(inter_mode::NEAREST_NEARESTMV));
        let cdf = at(&mut k.compound_mode, usize::from(ctx), 9)?;
        self.w.symbol(symbol, cdf);
        // drl_mode: of the modes written here only NEW_NEWMV and NEAR_NEARMV code it, the
        // first always at index 0 and the second at 1.
        let first = match inter.mode {
            inter_mode::NEW_NEWMV => Some(0),
            inter_mode::NEAR_NEARMV => Some(1),
            _ => None,
        };
        if let Some(first) = first
            && stack.found > first + 1
        {
            let cdf = at(&mut k.drl_mode, stack.drl_ctx(first), 3)?;
            self.w.symbol(0, cdf);
        }
        let idx = inter.ref_mv_idx;
        let (new0, new1) = match inter.mode {
            inter_mode::NEW_NEWMV => (true, true),
            inter_mode::NEAREST_NEWMV => (false, true),
            inter_mode::NEW_NEARESTMV => (true, false),
            _ => (false, false),
        };
        let preds = match inter.mode {
            inter_mode::GLOBAL_GLOBALMV => [[0, 0], [0, 0]],
            _ => [stack.mv(idx), stack.second(idx)],
        };
        for ((mv, pred), new) in [inter.mv, second].into_iter().zip(preds).zip([new0, new1]) {
            if mv.iter().any(|v| v.abs() >= 1 << 14) {
                return Err(mismatch);
            }
            if new {
                let diff = [mv[0] - pred[0], mv[1] - pred[1]];
                mvcode::write(&mut self.w, &mut k.mv, diff, ALLOW_HIGH_PRECISION_MV)?;
            } else if mv != pred {
                return Err(mismatch);
            }
        }
        Ok(())
    }
}
