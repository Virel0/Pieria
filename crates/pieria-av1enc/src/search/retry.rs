//! Trying again as intra blocks the blocks of an inter frame that the fast search predicted
//! badly. The fast search decides every superblock on its own, as inter blocks, which read
//! nothing of their neighbours; an intra block predicts from the samples above and beside it,
//! so these are tried afterwards, in decoding order, each from the reconstruction a decoder
//! will hold by then.

use super::Search;
use super::inter::INTRA_BITS;
use crate::frame::{Block, Node};

/// A block the fast search coded as an inter block and predicted badly, to try as an intra
/// block once its neighbours are reconstructed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Retry {
    /// Its 4 × 4 block row.
    pub(crate) r: usize,
    /// Its 4 × 4 block column.
    pub(crate) c: usize,
    /// What it cost as the inter block.
    pub(crate) cost: f64,
}

impl Search<'_> {
    /// Tries the blocks `retries` of the superblock at `r`, `c`, partitioned as `node` and
    /// already reconstructed, as intra blocks, keeping each where it costs less than the
    /// inter block did, and adding those kept to `kept`.
    pub(crate) fn retry_superblock(
        &mut self,
        (r, c): (usize, usize),
        node: &Node,
        retries: &[Retry],
        kept: &mut Vec<Block>,
    ) {
        let tile = self.frame.tile;
        self.frame.decoded.clear(r, c, tile);
        self.retry_node(node, &mut retries.iter().peekable(), kept);
    }

    fn retry_node(
        &mut self,
        node: &Node,
        retries: &mut std::iter::Peekable<std::slice::Iter<'_, Retry>>,
        kept: &mut Vec<Block>,
    ) {
        let b = match node {
            Node::Outside => return,
            Node::Split(quarters) => {
                for quarter in quarters.iter() {
                    self.retry_node(quarter, retries, kept);
                }
                return;
            }
            Node::Block(b) => b,
        };
        let inter = retries
            .next_if(|t| (t.r, t.c) == (b.r, b.c))
            .map(|t| t.cost);
        if let Some(inter) = inter {
            let before = self.save(b.r, b.c, b.bsl);
            let (intra, cost) = self.intra_leaf(b.r, b.c, b.bsl);
            if cost + self.lambda * INTRA_BITS < inter {
                if let Node::Block(block) = intra {
                    kept.push(*block);
                }
                return;
            }
            self.restore(&before);
        }
        for plane in 0..3 {
            let sub = usize::from(plane > 0);
            self.mark(plane, b.r, b.c, (1 << b.bsl) >> sub);
        }
    }
}
