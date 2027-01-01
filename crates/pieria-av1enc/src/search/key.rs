//! The fast search of a key frame, for presets with no time to code a square several ways.
//! A square is decided top down, once. Its luma is predicted from the samples already
//! reconstructed around it with each of [`MODES`], and the mode nearest the source kept, by
//! the sum of absolute differences and a guess at the mode's bits. A square its mode
//! predicts within [`WHOLE`] of the quantizer's step a sample is coded whole; others are
//! split, down to 8 × 8. A block is coded once: its luma with that mode and the DCT, its
//! chroma with the same mode and the transform type the mode implies.

use super::intra::mode_bits;
use super::{Search, block};
use crate::frame::{Block, Node};
use crate::predict::{Edges, Place, edges, predict};
use crate::simd;
use crate::tables::{mode, tx_type};

/// The modes tried: those without an angle to search, and straight down and across.
const MODES: [u8; 7] = [
    mode::DC,
    mode::V,
    mode::H,
    mode::SMOOTH,
    mode::SMOOTH_V,
    mode::SMOOTH_H,
    mode::PAETH,
];

/// A square is coded whole where its nearest mode leaves at most this share of the
/// quantizer's step a sample: numerator and denominator.
const WHOLE: (u64, u64) = (3, 16);

impl Search<'_> {
    /// Decides and reconstructs the superblock at 4 × 4 block row `r`, column `c` of a key
    /// frame, each square once.
    pub(crate) fn key_superblock(&mut self, r: usize, c: usize) -> Node {
        self.key_split(r, c, 4)
    }

    /// The square at `r`, `c` as four quarters.
    fn key_split(&mut self, r: usize, c: usize, bsl: u32) -> Node {
        let half = 1usize << (bsl - 1);
        let a = self.key_node(r, c, bsl - 1);
        let b = self.key_node(r, c + half, bsl - 1);
        let d = self.key_node(r + half, c, bsl - 1);
        let e = self.key_node(r + half, c + half, bsl - 1);
        Node::Split(Box::new([a, b, d, e]))
    }

    /// Decides and reconstructs the square at `r`, `c`.
    fn key_node(&mut self, r: usize, c: usize, bsl: u32) -> Node {
        if r >= self.frame.mi_rows || c >= self.frame.mi_cols {
            return Node::Outside;
        }
        let half = 1usize << (bsl - 1);
        let whole = r + half < self.frame.mi_rows && c + half < self.frame.mi_cols;
        if bsl > 1 && !whole {
            return self.key_split(r, c, bsl);
        }
        let (x, y, log2) = (c * 4, r * 4, bsl + 2);
        let place = self.place(0, x, y, log2, r, c);
        let e = edges(&self.frame.recon[0], &place);
        let source = block(&self.frame.source[0], x, y, 1 << log2);
        let (y_mode, sad, pred) = nearest_mode(&e, &place, &source, self.lambda.sqrt());
        // The quantizer's step in samples.
        let step = (self.quantizer.ac() as u64 / 8).max(1);
        if bsl > 1 && !predicted_whole(sad, source.len() as u64, step) {
            return self.key_split(r, c, bsl);
        }
        let luma = self.trial(0, x, y, bsl as usize, tx_type::DCT_DCT, &pred, &source);
        self.apply(0, x, y, 1 << log2, &luma.recon);
        self.mark(0, r, c, 1 << bsl);
        let (uv_mode, u, v, _) = self.chroma(r, c, bsl, Some(y_mode));
        let skip = [&luma.levels, &u, &v]
            .iter()
            .all(|l| l.iter().all(|&x| x == 0));
        // None of a skipped block's levels is read: it holds none.
        let levels = if skip {
            Default::default()
        } else {
            [luma.levels, u, v]
        };
        let block = Block {
            r,
            c,
            bsl,
            y_mode,
            uv_mode,
            tx_type: tx_type::DCT_DCT,
            skip,
            levels,
            inter: None,
            second: Default::default(),
        };
        self.frame.grid.store(&block);
        Node::Block(Box::new(block))
    }
}

/// Whether a square of `area` samples whose nearest mode leaves the sum of absolute
/// differences `sad` is coded whole: within [`WHOLE`] of the quantizer's `step` a sample.
fn predicted_whole(sad: u64, area: u64, step: u64) -> bool {
    sad * WHOLE.1 <= area * step * WHOLE.0
}

/// The mode of [`MODES`] whose prediction from `e` is nearest `source`, by the sum of
/// absolute differences plus `bit` for each bit the mode is guessed to take, the first on a
/// tie; with that sum and the prediction.
fn nearest_mode(e: &Edges, place: &Place, source: &[u16], bit: f64) -> (u8, u64, Vec<u16>) {
    let mut best = (mode::DC, u64::MAX, f64::MAX);
    let mut kept = vec![0; source.len()];
    let mut pred = vec![0; source.len()];
    for m in MODES {
        predict(e, place, m, 0, &mut pred);
        let sad = u64::from(simd::rows::sad(simd::level(), source, &pred));
        // A sum of integers well under 2^53.
        let score = sad as f64 + bit * mode_bits(m);
        if score < best.2 {
            best = (m, sad, score);
            std::mem::swap(&mut kept, &mut pred);
        }
    }
    (best.0, best.1, kept)
}

/// [`nearest_mode`] for samples of 32 bits.
#[cfg(test)]
fn nearest(e: &Edges, place: &Place, source: &[i32], bit: f64) -> (u8, u64, Vec<i32>) {
    let source: Vec<u16> = source.iter().map(|&s| s as u16).collect();
    let (m, sad, kept) = nearest_mode(e, place, &source, bit);
    (m, sad, kept.into_iter().map(i32::from).collect())
}

#[cfg(test)]
mod tests;
