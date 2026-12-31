//! What [`crate::Preset::LIVE`] adds around the fast search of a superblock: a vector for
//! each of its quarters from the small copies of the reference (`crate::coarse`), and its
//! quarters joined into one block where they come out alike.

use super::Search;
use crate::frame::{Block, Mv, Node};
use crate::inter::Reference;

/// How far the coarse search looks for a superblock on the reference's smallest copy, in
/// its samples: 8 of the frame's each, so 48 samples.
pub(crate) const REACH: i32 = 6;

impl Search<'_> {
    /// Has the coarse search, where the reference comes with small copies, give each quarter
    /// of the superblock at `r`, `c` a vector, starting from `scouts`.
    pub(super) fn coarse_quarters(
        &mut self,
        r: usize,
        c: usize,
        reference: &Reference<'_>,
        scouts: &[Mv],
    ) {
        self.scratch.coarse = false;
        let Some(coarse) = reference.coarse() else {
            return;
        };
        let [source, ..] = self.frame.source;
        let (at, depth) = ((c * 4, r * 4), self.frame.bit_depth);
        let mut starts = scouts.to_vec();
        starts.push([0, 0]);
        self.scratch.quarters = coarse.quarters(source, at, depth, &starts);
        self.scratch.coarse = true;
    }

    /// The square of `1 << bsl` 4 × 4 blocks at `r`, `c` as one block, where its four
    /// `quarters` are whole blocks predicted alike without residual: the same samples for a
    /// quarter of the blocks to code.
    pub(super) fn joined(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        quarters: &[Node; 4],
    ) -> Option<Node> {
        let part = |node: &Node| match node {
            Node::Block(b) if b.skip && b.bsl + 1 == bsl => b.inter,
            _ => None,
        };
        let [first, rest @ ..] = quarters;
        let inter = part(first)?;
        if !rest.iter().all(|q| part(q) == Some(inter)) {
            return None;
        }
        let block = Block {
            r,
            c,
            bsl,
            y_mode: inter.mode,
            skip: true,
            inter: Some(inter),
            ..Block::default()
        };
        self.frame.grid.store(&block);
        Some(Node::Block(Box::new(block)))
    }
}
