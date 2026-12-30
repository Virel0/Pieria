//! How a stream's rate has its blocks quantised.

use super::Shape;
use crate::Rate;
use crate::tables::MAX_QP;

impl Shape {
    /// Sets how blocks are quantised and chosen for `rate`.
    pub(crate) fn steer(&mut self, rate: Rate) {
        self.deltas = !matches!(rate, Rate::Quantiser(_));
        self.careful = self.deltas;
        self.thorough = matches!(rate, Rate::Quality { .. });
        if matches!(rate, Rate::Bits { .. }) {
            // As fine as it takes to spend them.
            self.finest = 0;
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
