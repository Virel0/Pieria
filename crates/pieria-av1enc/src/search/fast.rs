//! The fast search of an inter frame, for presets with no time to try a block several ways.
//! A square is decided top down from what a cheap motion search measures: one vector from
//! those handed down (a coarse search's for the superblock and those around it, then the
//! vector of the square above and of the quarters before it), by sums of absolute differences
//! read straight from the planes. A square that its vector predicts well enough, or evenly
//! over its quarters, is coded whole, once: predicted as the decoder will and, unless it is
//! predicted well enough to go without, its residual transformed with the DCT, or left out
//! where that costs less. Others are split.
//!
//! Nothing here reads another superblock: not its samples, and not its vectors, since the
//! motion vector stack is left to the tile's writer, which picks the mode that codes each
//! vector ([`inter_mode::ANY`]). So a frame's superblocks are searched in any order, all at
//! once. A block predicted badly is listed to be tried as an intra block afterwards
//! (`retry`), which does read its neighbours.

use super::inter::{Candidate, Choice};
use super::retry::Retry;
use super::{Search, block_into};
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Inter, Mv, Node, inter_mode};
use crate::inter::Reference;
use crate::motion::{self, APART_LIMIT, Spot};
use crate::mvcode;
use crate::mvstack::{self, Stack};
use crate::tables::tx_type;

impl Search<'_> {
    /// Decides and reconstructs the superblock at `r`, `c` of an inter frame as inter blocks
    /// alone, starting its motion search from `scouts`, the first being its own. Gives also
    /// the blocks to try again as intra blocks, in decoding order.
    pub(crate) fn fast_superblock(
        &mut self,
        r: usize,
        c: usize,
        reference: &Reference<'_>,
        scouts: &[Mv],
    ) -> (Node, Vec<Retry>) {
        let mut retries = Vec::new();
        self.coarse_quarters(r, c, reference, scouts);
        let node = self.fast_node(r, c, 4, reference, scouts, &mut retries);
        (node, retries)
    }

    /// Decides and reconstructs the square at `r`, `c` of an inter frame, `hints` being the
    /// vectors to start from: first the one its own is coded against in the search's
    /// reckoning (the vector of the square it is a quarter of), then any others.
    fn fast_node(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        reference: &Reference<'_>,
        hints: &[Mv],
        retries: &mut Vec<Retry>,
    ) -> Node {
        if r >= self.frame.mi_rows || c >= self.frame.mi_cols {
            return Node::Outside;
        }
        let half = 1usize << (bsl - 1);
        let whole = r + half < self.frame.mi_rows && c + half < self.frame.mi_cols;
        if bsl > 1 && !whole {
            return self.fast_split(r, c, bsl, reference, hints, retries);
        }
        let n = 4usize << bsl;
        let (x, y) = (c * 4, r * 4);
        let area = (n * n) as u64;
        // The quantizer's step in samples: differences well under it leave no coefficients.
        let step = (self.quantizer.ac() as u64 / 8).max(1);
        let spot = Spot {
            x,
            y,
            n,
            frame: (self.frame.width, self.frame.height),
        };
        let [source, ..] = self.frame.source;
        // The stack as the superblock's own blocks alone give it: a guess at the one the
        // block is written with, which may also hold vectors of the superblocks around.
        let grid = &self.frame.grid;
        let written = |r, c| grid.entry(r, c).written;
        let tile = self.frame.tile;
        let stack = mvstack::find_in(grid, written, tile, (r, c, bsl), ALLOW_HIGH_PRECISION_MV);
        let origin = match stack.found {
            0 => hints.first().copied().unwrap_or([0, 0]),
            _ => stack.pred(inter_mode::NEWMV, 0),
        };
        let mut starts = vec![origin];
        starts.extend_from_slice(hints);
        starts.extend([stack.mv(1), [0, 0]]);
        let work = (self.lambda.sqrt(), area * step / 16);
        let from = (starts.as_slice(), origin);
        let bytes = self.bytes(r, c);
        let source = (source, bytes.as_ref());
        let (mv, sad) = motion::search_within(reference, source, &spot, from, work, APART_LIMIT);
        if bsl > 1 && self.splits(reference, &spot, mv, sad, step) {
            return self.fast_split(r, c, bsl, reference, &[mv], retries);
        }
        let mut sources = std::mem::take(&mut self.scratch.sources);
        for (plane, (out, from)) in sources.iter_mut().zip(self.frame.source).enumerate() {
            let sub = usize::from(plane > 0);
            block_into(from, x >> sub, y >> sub, n >> sub, out);
        }
        // The refinement leaves its prediction for the vector it settles on: the block's luma.
        let refined = match self.effort.live {
            true => sad * LIVE_REFINE > area * step,
            false => sad > work.1,
        };
        let (mv, luma) = if refined {
            let target = motion::Target {
                source: &sources[0],
                x,
                y,
                n,
                frame: spot.frame,
                bit_depth: self.frame.bit_depth,
            };
            let room = &mut self.scratch.inter;
            motion::refine_kept(reference, &target, (mv, origin), work.0, room)
        } else {
            (mv, false)
        };
        let candidate = candidate(&stack, origin, mv);
        // Without a transform type to try, the block is coded without residual.
        let live = self.effort.live;
        let well = match live {
            true => sad * LIVE_WELL <= area * step,
            false => predicted_well(sad, area, step),
        };
        let kinds: &[u8] = if well { &[] } else { &[tx_type::DCT_DCT] };
        let at = (x, y, bsl);
        let choice: Choice = self.evaluate(&candidate, at, reference, &sources, (kinds, luma));
        self.scratch.sources = sources;
        let badly = match live {
            true => sad > area * step,
            false => predicted_badly(sad, area, step),
        };
        if bsl < 4 && !choice.skip && badly {
            let cost = choice.cost;
            retries.push(Retry { r, c, cost });
        }
        self.apply_inter(r, c, bsl, choice).0
    }

    /// Whether the square `spot`, predicted by `mv` with the sum of absolute differences
    /// `sad`, is split: a 64 × 64 square unless it can go without residual, a smaller one if
    /// it is predicted badly and one quarter much worse than the rest.
    fn splits(&self, reference: &Reference<'_>, spot: &Spot, mv: Mv, sad: u64, step: u64) -> bool {
        let area = (spot.n * spot.n) as u64;
        let bounds = self.effort.bounds();
        if spot.n == 64 {
            return sad * bounds.whole_64 > area * step;
        }
        if sad * bounds.whole <= area * step {
            return false;
        }
        let half = spot.n / 2;
        let whole = (i64::from(mv[1] >> 3), i64::from(mv[0] >> 3));
        let part = (mv[1] & 4 != 0, mv[0] & 4 != 0);
        let [source, ..] = self.frame.source;
        let bytes = self.bytes(spot.y / 4, spot.x / 4);
        let measure = |block| {
            bytes
                .and_then(|bytes| reference.sad_bytes(&bytes, block, (whole, part), u64::MAX))
                .unwrap_or_else(|| reference.sad(source, block, whole, part))
        };
        let worst = [(0, 0), (half, 0), (0, half), (half, half)]
            .into_iter()
            .map(|(ox, oy)| measure((spot.x + ox, spot.y + oy, half)))
            .max()
            .unwrap_or(0);
        spot.n == 32 || worst * 8 > sad * 3
    }

    /// The square at `r`, `c` as four quarters, each starting from `hints` and from the
    /// vectors of the quarters before it.
    fn fast_split(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        reference: &Reference<'_>,
        hints: &[Mv],
        retries: &mut Vec<Retry>,
    ) -> Node {
        let half = 1usize << (bsl - 1);
        let mut hints = hints.to_vec();
        let (r0, c0) = (r, c);
        let mut quarter = |search: &mut Self, r: usize, c: usize| {
            // A quarter of a superblock starts from the coarse search's vector for it too.
            let k = usize::from(r > r0) * 2 + usize::from(c > c0);
            let own = search.scratch.quarters.get(k).copied();
            let own = own.filter(|mv| bsl == 4 && search.scratch.coarse && !hints.contains(mv));
            hints.extend(own);
            let node = search.fast_node(r, c, bsl - 1, reference, &hints, retries);
            if let Some(own) = own {
                hints.retain(|mv| *mv != own);
            }
            if let Some(mv) = vector(&node).filter(|mv| !hints.contains(mv)) {
                hints.push(mv);
            }
            node
        };
        let a = quarter(self, r, c);
        let b = quarter(self, r, c + half);
        let d = quarter(self, r + half, c);
        let e = quarter(self, r + half, c + half);
        let quarters = [a, b, d, e];
        match self
            .effort
            .live
            .then(|| self.joined(r, c, bsl, &quarters))
            .flatten()
        {
            Some(whole) => whole,
            None => Node::Split(Box::new(quarters)),
        }
    }
}

/// For [`crate::Preset::LIVE`], the divisor of the quantizer's step that a block's mean
/// absolute difference a sample must stay within to go without residual, its transform not
/// tried: past it the block is coded both ways and the cheaper kept. Its blocks are tried
/// again as intra blocks past one step a sample. A thirty-second of the step at first; a
/// twenty-fourth measured as many bytes at the same VMAF and 0.3 points more at the same
/// SSIM for 1.8 % fewer instructions (`docs/decisions/av1-encoder.md`).
pub(crate) const LIVE_WELL: u64 = 24;

/// For [`crate::Preset::LIVE`], the divisor of the quantizer's step that a block's mean
/// absolute difference a sample must pass for its vector to be refined to quarter samples:
/// a twelfth, where the search stops at a sixteenth.
pub(crate) const LIVE_REFINE: u64 = 12;

/// The vector of the first inter block of `node`, if it has one.
pub(crate) fn vector(node: &Node) -> Option<Mv> {
    match node {
        Node::Block(b) => b.inter.map(|i| i.mv),
        Node::Split(quarters) => quarters.iter().find_map(vector),
        Node::Outside => None,
    }
}

/// Whether a block of `area` samples whose vector leaves the sum of absolute differences `sad`
/// is predicted well enough to go without residual, its transform not even tried: within a
/// third of the quantizer's `step` a sample. Comparing costs codes residuals in such blocks
/// that measured not worth their bits.
fn predicted_well(sad: u64, area: u64, step: u64) -> bool {
    sad * 3 <= area * step
}

/// Whether a block of `area` samples whose vector leaves the sum of absolute differences `sad`
/// is predicted badly enough to be tried as an intra block too: over twice the quantizer's
/// `step` a sample. Lower, and blocks an inter prediction serves pay for an intra search;
/// higher, and new picture content is coded from the wrong place.
fn predicted_badly(sad: u64, area: u64, step: u64) -> bool {
    sad > area * step * 2
}

/// The vector `mv` as a candidate whose mode the tile's writer picks, with a guess at its
/// bits from `stack`, the stack the superblock's own blocks give, and `origin`, the vector
/// it is taken to be coded against: the bits of the mode that predicts it exactly where one
/// does, else those of `NEWMV` and the difference.
pub(crate) fn candidate(stack: &Stack, origin: Mv, mv: Mv) -> Candidate {
    let diff = [mv[0] - origin[0], mv[1] - origin[1]];
    let found = stack.found > 0;
    let bits = if mv == origin || (found && mv == stack.pred(inter_mode::NEARESTMV, 0)) {
        1.0
    } else if mv == [0, 0] {
        2.5
    } else if found && mv == stack.pred(inter_mode::NEARMV, 1) {
        3.0
    } else if diff
        .iter()
        .all(|&d| mvcode::codable(d, ALLOW_HIGH_PRECISION_MV))
    {
        1.0 + mvcode::estimate_bits(diff)
    } else {
        // Past any codable difference, which `APART_LIMIT` rules out.
        f64::from(u8::MAX)
    };
    Candidate {
        inter: Inter {
            mode: inter_mode::ANY,
            ref_mv_idx: 0,
            mv,
        },
        bits,
    }
}

#[cfg(test)]
mod tests {
    use super::{predicted_badly, predicted_well};

    #[test]
    fn intra_is_tried_only_past_twice_the_step_a_sample() {
        // A 16 × 16 block at a step of 13: 256 · 13 · 2 = 6656 is the last sum left to inter.
        assert!(!predicted_badly(6656, 256, 13));
        assert!(predicted_badly(6657, 256, 13));
        // And the same a sample at 8 × 8 and 32 × 32, whatever the step.
        for (area, step) in [(64, 1), (64, 40), (1024, 7)] {
            assert!(!predicted_badly(area * step * 2, area, step));
            assert!(predicted_badly(area * step * 2 + 1, area, step));
        }
    }

    #[test]
    fn the_transform_is_tried_only_past_a_third_of_the_step_a_sample() {
        // A 16 × 16 block at a step of 12: 256 · 12 / 3 = 1024 is the last sum left alone.
        assert!(predicted_well(1024, 256, 12));
        assert!(!predicted_well(1025, 256, 12));
        // A step that doesn't divide by three: 64 · 13 / 3 is 277 and a third.
        assert!(predicted_well(277, 64, 13));
        assert!(!predicted_well(278, 64, 13));
        assert!(predicted_well(0, 1024, 1));
    }
}
