//! The stack's entries as blocks of frames with two reference frames read them: which of a
//! neighbour's vectors is a candidate, the second vector of each entry, and the mode that
//! codes a block's two vectors.

use super::{Finder, MAX_STACK, Stack};
use crate::frame::{Inter, Mv, Refs, inter_mode};

impl Stack {
    /// `RefStackMv[ idx ][ 1 ]`.
    pub(crate) fn second(&self, idx: usize) -> Mv {
        self.seconds.get(idx).copied().unwrap_or([0, 0])
    }

    /// Sets entry `idx` to the vectors `mv` and `second` with `weight`.
    pub(super) fn set(&mut self, idx: usize, mv: Mv, second: Mv, weight: u32) {
        if let (Some(m), Some(s), Some(w)) = (
            self.mvs.get_mut(idx),
            self.seconds.get_mut(idx),
            self.weights.get_mut(idx),
        ) {
            (*m, *s, *w) = (mv, second, weight);
        }
    }

    /// Adds `weight` to the entry of the vectors `mv` and `second`, or puts them on the stack
    /// with it where there is room.
    pub(super) fn push(&mut self, mv: Mv, second: Mv, weight: u32) {
        let pairs = self.mvs.iter().zip(&self.seconds).take(self.found);
        if let Some(i) = pairs
            .into_iter()
            .position(|(&m, &s)| (m, s) == (mv, second))
        {
            if let Some(w) = self.weights.get_mut(i) {
                *w += weight;
            }
        } else if self.found < MAX_STACK {
            self.set(self.found, mv, second, weight);
            self.found += 1;
        }
    }

    /// How the vectors `mv` (into `LAST_FRAME`) and `second` (into `BWDREF_FRAME`) of a block
    /// with both are coded with this stack: as the mode that predicts both exactly where one
    /// does, else one that codes one or both as differences from the first entry; none if a
    /// difference can't be coded.
    pub(crate) fn code_pair(&self, mv: Mv, second: Mv, allow_hp: bool) -> Option<Inter> {
        let of = |mode, ref_mv_idx| Inter {
            mode,
            ref_mv_idx,
            mv,
        };
        let first = (self.mv(0), self.second(0));
        if (mv, second) == first {
            return Some(of(inter_mode::NEAREST_NEARESTMV, 0));
        }
        if (mv, second) == ([0, 0], [0, 0]) {
            return Some(of(inter_mode::GLOBAL_GLOBALMV, 0));
        }
        if self.found > 1 && (mv, second) == (self.mv(1), self.second(1)) {
            return Some(of(inter_mode::NEAR_NEARMV, 1));
        }
        let codable = |v: Mv, pred: Mv| {
            let fits = |d: i32| crate::mvcode::codable(d, allow_hp);
            fits(v[0] - pred[0]) && fits(v[1] - pred[1])
        };
        if mv == first.0 && codable(second, first.1) {
            return Some(of(inter_mode::NEAREST_NEWMV, 0));
        }
        if second == first.1 && codable(mv, first.0) {
            return Some(of(inter_mode::NEW_NEARESTMV, 0));
        }
        (codable(mv, first.0) && codable(second, first.1)).then(|| of(inter_mode::NEW_NEWMV, 0))
    }
}

impl<F: Fn(usize, usize) -> bool, N: Fn(usize, usize) -> bool> Finder<'_, F, N> {
    /// The vectors the inter block at `mr`, `mc`, whose first is `mv`, offers the block in
    /// hand, lowered to its precision: its vector into the same reference frame, or both of
    /// a block with the same two; none where it predicts from other frames.
    pub(super) fn candidate(&self, mr: isize, mc: isize, mv: Mv) -> Option<(Mv, Mv)> {
        let theirs = self.grid.second(mr as usize, mc as usize);
        let own = match (self.refs, theirs.refs) {
            (Refs::Both, Refs::Both) => return Some((self.lower(mv), self.lower(theirs.mv))),
            (Refs::Both, _) => return None,
            (Refs::Last, Refs::Last | Refs::Both) | (Refs::Back, Refs::Back) => mv,
            (Refs::Back, Refs::Both) => theirs.mv,
            (Refs::Last, Refs::Back) | (Refs::Back, Refs::Last) => return None,
        };
        Some((self.lower(own), [0, 0]))
    }
}
