//! How a stream's rate has its blocks quantised.

use super::Shape;
use crate::Rate;
use crate::tables::MAX_QP;

/// A stream held to a rate of a bit for as many luma samples, or for fewer, is dense: 2.1 Mbit/s
/// for 1280x544 at 24 pictures a second.
const DENSE: u64 = 8;

impl Shape {
    /// Sets how blocks are quantised and chosen for `rate`.
    pub(crate) fn steer(&mut self, rate: Rate) {
        self.deltas = !matches!(rate, Rate::Quantiser(_));
        self.careful = self.deltas;
        self.thorough = matches!(rate, Rate::Quality { .. });
        if let Rate::Bits { target, .. } = rate {
            // As fine as it takes to spend them.
            self.finest = 0;
            let [width, height] = self.coded.map(|s| s as u64);
            let [frames, seconds] = self.rate.map(u64::from);
            let samples = (width * height).saturating_mul(frames);
            self.dense = target.saturating_mul(seconds).saturating_mul(DENSE) >= samples;
        }
    }

    /// `QpBdOffset`: how many steps under 0 the quantisers of samples of more than 8 bits go.
    /// Blocks' quantisers are kept with it, from 0, and [`super::Header::qp`] is without.
    pub(crate) fn offset(&self) -> u8 {
        6 * (self.depth - 8) as u8
    }

    /// The coarsest quantiser of a block.
    pub(crate) fn coarsest(&self) -> u8 {
        MAX_QP + self.offset()
    }
}
