//! Measuring a band for coupling: the products of the coupled channels' coefficients two by
//! two, from which come the signs that keep their sum from cancelling, the coupling channel's
//! power and what coupling would lose of each channel.

use super::super::frame::BLOCKS;
use crate::allocation::BINS;
use crate::state::MAX_FULL;

/// The products of the coupled channels' coefficients, two by two, summed over one band and
/// the frame's blocks: each channel's power, and how much any two agree.
pub(super) struct Sums {
    products: [[f32; MAX_FULL]; MAX_FULL],
    channels: usize,
}

impl Sums {
    /// The sums over bins `lo` to `hi` of every block, for the channels `coupled`.
    pub(super) fn new(
        coefficients: &[[[f32; BINS]; BLOCKS]],
        coupled: &[usize],
        (lo, hi): (usize, usize),
    ) -> Self {
        let mut products = [[0f32; MAX_FULL]; MAX_FULL];
        let band = |ch: usize, block: usize| {
            let blocks = coefficients.get(ch).and_then(|c| c.get(block));
            blocks.and_then(|b| b.get(lo..hi)).unwrap_or_default()
        };
        for (i, &x) in coupled.iter().enumerate() {
            for (j, &y) in coupled.iter().enumerate().skip(i) {
                let mut p = 0f32;
                for block in 0..BLOCKS {
                    let pairs = band(x, block).iter().zip(band(y, block));
                    p += pairs.map(|(u, v)| u * v).sum::<f32>();
                }
                for (r, k) in [(i, j), (j, i)] {
                    if let Some(slot) = products.get_mut(r).and_then(|row| row.get_mut(k)) {
                        *slot = p;
                    }
                }
            }
        }
        Self {
            products,
            channels: coupled.len(),
        }
    }

    /// The product of the `i`th and `j`th coupled channels.
    pub(super) fn product(&self, i: usize, j: usize) -> f32 {
        self.products
            .get(i)
            .and_then(|row| row.get(j))
            .copied()
            .unwrap_or(0.0)
    }

    /// The sign each coupled channel is added with: each turned to agree with the sum of those
    /// before it, so the sum doesn't cancel.
    pub(super) fn signs(&self) -> [f32; MAX_FULL] {
        let mut signs = [1f32; MAX_FULL];
        for i in 1..self.channels {
            let agreement: f32 = (0..i)
                .map(|j| self.product(i, j) * signs.get(j).copied().unwrap_or(1.0))
                .sum();
            if let Some(sign) = signs.get_mut(i) {
                *sign = if agreement < 0.0 { -1.0 } else { 1.0 };
            }
        }
        signs
    }

    /// The power of the coupling channel the channels make with `signs`: their average.
    pub(super) fn power(&self, signs: &[f32; MAX_FULL]) -> f32 {
        let n = self.channels;
        let mut sum = 0.0;
        for (i, &si) in signs.iter().enumerate().take(n) {
            for (j, &sj) in signs.iter().enumerate().take(n) {
                sum += si * sj * self.product(i, j);
            }
        }
        sum / (n * n).max(1) as f32
    }

    /// The largest share of a channel's power that coupling the channels with `signs` loses:
    /// each channel is rebuilt as the coupling channel scaled to its power, turned over only
    /// where a phase flag can say so (`phase`, the second of two channels).
    pub(super) fn loss(&self, signs: &[f32; MAX_FULL], phase: bool) -> f32 {
        let n = self.channels;
        let cpl = self.power(signs);
        let mut worst = 0f32;
        for i in 0..n {
            let own = self.product(i, i);
            if own <= 0.0 {
                continue;
            }
            if cpl <= 0.0 {
                return f32::MAX;
            }
            let shared: f32 = (0..n)
                .map(|j| self.product(i, j) * signs.get(j).copied().unwrap_or(1.0))
                .sum::<f32>()
                / n as f32;
            let turned = if phase && i == 1 { signs[1] } else { 1.0 };
            // |c − g·s|² with the gain g = √(own/cpl) that matches the powers.
            let lost = 2.0 * own - 2.0 * turned * (own / cpl).sqrt() * shared;
            worst = worst.max(lost / own);
        }
        worst
    }
}
