//! The extra search process (7.10.2.12) and the add extra MV candidate process (7.10.2.13):
//! with fewer than two candidates found, the vectors of the neighbours above and to the left
//! whatever their reference frames, turned about where theirs lies on the other side of the
//! frame in hand, then the global (zero) vectors.

use super::{Finder, MAX_STACK};
use crate::frame::Mv;

/// `RefIdMvs` and `RefDiffMvs` with their counts, for each of a block's two reference frames.
#[derive(Default)]
struct Found {
    same: [[Mv; 2]; 2],
    same_count: [usize; 2],
    other: [[Mv; 2]; 2],
    other_count: [usize; 2],
}

impl<F: Fn(usize, usize) -> bool, N: Fn(usize, usize) -> bool> Finder<'_, F, N> {
    /// The extra search.
    pub(super) fn extra_search(&mut self) {
        let w4 = self.n4.min(16).min(self.cols - self.c);
        let h4 = self.n4.min(16).min(self.rows - self.r);
        let num4x4 = w4.min(h4);
        let mut found = Found::default();
        for pass in 0..2 {
            let mut idx = 0;
            while idx < num4x4 && self.stack.found < 2 {
                let (mr, mc) = if pass == 0 {
                    (self.r - 1, self.c + idx)
                } else {
                    (self.r + idx, self.c - 1)
                };
                if !self.inside(mr, mc) {
                    break;
                }
                self.add_extra(mr, mc, &mut found);
                idx += 1 << self.entry(mr, mc).size;
            }
        }
        if self.refs.compound() {
            self.combine(&found);
        } else {
            for m in self.stack.mvs.iter_mut().take(2).skip(self.stack.found) {
                *m = [0, 0];
            }
        }
    }

    /// The candidate at `mr`, `mc`, for the extra search.
    fn add_extra(&mut self, mr: isize, mc: isize, found: &mut Found) {
        if !self.entry(mr, mc).inter {
            return;
        }
        let (r, c) = (mr as usize, mc as usize);
        let frames = self.grid.frames(r, c);
        let own = self.refs.frames();
        for (cand_frame, cand_mv) in frames.into_iter().zip(self.grid.mvs(r, c)) {
            if cand_frame <= 0 {
                continue;
            }
            // `RefFrameSignBias`: 1 for `BWDREF_FRAME`, which is shown after the frame in
            // hand wherever a block names it, and 0 for `LAST_FRAME`.
            let bias = |frame: i8| frame == crate::frame::second::BWDREF;
            let flipped = cand_mv.map(i32::wrapping_neg);
            let towards = |frame: i8| match bias(cand_frame) != bias(frame) {
                true => flipped,
                false => cand_mv,
            };
            if !self.refs.compound() {
                let [frame, _] = own;
                let mv = towards(frame);
                let s = &mut self.stack;
                if !s.mvs.iter().take(s.found).any(|&m| m == mv) && s.found < MAX_STACK {
                    s.set(s.found, mv, [0, 0], 2);
                    s.found += 1;
                }
                continue;
            }
            for (list, &frame) in own.iter().enumerate() {
                let (Some(same), Some(other)) = (
                    found.same_count.get_mut(list),
                    found.other_count.get_mut(list),
                ) else {
                    continue;
                };
                if cand_frame == frame && *same < 2 {
                    let slot = found.same.get_mut(list).and_then(|m| m.get_mut(*same));
                    if let Some(slot) = slot {
                        *slot = cand_mv;
                    }
                    *same += 1;
                } else if cand_frame != frame && *other < 2 {
                    let slot = found.other.get_mut(list).and_then(|m| m.get_mut(*other));
                    if let Some(slot) = slot {
                        *slot = towards(frame);
                    }
                    *other += 1;
                }
            }
        }
    }

    /// The end of the extra search for a block with two reference frames: pairs put together
    /// from what the neighbours gave each frame, then zero.
    fn combine(&mut self, found: &Found) {
        let mut combined = [[[0i32; 2]; 2]; 2];
        for list in 0..2 {
            let take = |mvs: &[[Mv; 2]; 2], counts: &[usize; 2]| {
                let n = counts.get(list).copied().unwrap_or(0);
                mvs.get(list)
                    .copied()
                    .unwrap_or_default()
                    .into_iter()
                    .take(n)
            };
            let candidates = take(&found.same, &found.same_count)
                .chain(take(&found.other, &found.other_count))
                .chain(std::iter::repeat([0, 0]));
            for (pair, mv) in combined.iter_mut().zip(candidates) {
                if let Some(slot) = pair.get_mut(list) {
                    *slot = mv;
                }
            }
        }
        let [[a0, a1], [b0, b1]] = combined;
        let s = &mut self.stack;
        if s.found == 1 {
            let first = [s.mv(0), s.second(0)];
            let (m, n) = if [a0, a1] == first {
                (b0, b1)
            } else {
                (a0, a1)
            };
            s.set(1, m, n, 2);
            s.found = 2;
        } else {
            s.set(s.found, a0, a1, 2);
            s.set(s.found + 1, b0, b1, 2);
            s.found += 2;
        }
    }
}
