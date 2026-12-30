//! How a stream's rate has its blocks quantised.

use super::Shape;
use crate::Rate;
use crate::tables::MAX_QP;

/// A stream held to a rate of a bit for as many luma samples, or for fewer, is dense: 2.1 Mbit/s
/// for 1280x544 at 24 pictures a second.
const DENSE: u64 = 8;

/// What a live stream takes to encode, in luma samples a second, each bit a second counted as the
/// time of so many: up to where there is time to spare, and from where on there is the least. A
/// stream of 24 pictures a second comes to these with 640x360 at 0.9 Mbit/s and with 1920x1080 at 6.
const BIT: u64 = 5;
const EASY: u64 = 10_000_000;
const HARD: u64 = 80_000_000;

/// The most [`Shape::haste`].
const HASTE: u64 = 40;

impl Shape {
    /// Has the stream made as fast as it is played, or not, at `rate`.
    pub(crate) fn live(&mut self, live: bool, rate: Rate) {
        self.live = live;
        let Rate::Bits { target, .. } = rate else {
            return;
        };
        let [width, height] = self.coded.map(|s| s as u64);
        let [frames, seconds] = self.rate.map(u64::from);
        let work = width * height * frames / seconds.max(1) + BIT * target;
        self.haste = HASTE * (work.clamp(EASY, HARD) - EASY) / (HARD - EASY);
    }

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

    /// The binary logarithm of the size of the blocks that have a quantiser each.
    pub(crate) fn group_log2(&self) -> u32 {
        if self.deltas { 4 } else { self.ctu_log2 }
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
