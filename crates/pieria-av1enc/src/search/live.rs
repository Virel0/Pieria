//! What the search does for [`crate::Preset::LIVE`] alone: chroma at a quantizer of its own,
//! and levels straight from the samples.

use super::{Search, Trial};
use crate::forward::{Quick, Steps};
use crate::quant::Quantizer;
use crate::tables::tx_type::DCT_DCT;

/// What [`crate::Preset::LIVE`] multiplies the multiplier by: measured on film against
/// another encoder, by bytes at equal VMAF and SSIM, where [`super::lambda`]'s own was
/// measured on synthetic clips by bytes at equal PSNR.
pub(crate) const LIVE_LAMBDA: f64 = 0.5;
/// The bits [`crate::Preset::LIVE`] takes off what an inter block costs without residual
/// when it is held against the block with one: of 0 to 80, 20 took the fewest bytes on
/// film at the same VMAF, SSIM and luma PSNR (`docs/decisions/av1-encoder.md`).
pub(crate) const LIVE_SKIP: f64 = 20.0;

impl Search<'_> {
    /// The quantizer of `plane`, and how the quick DCT's coefficients become levels with it.
    pub(super) fn levels_in(&self, plane: usize) -> (Quantizer, Steps) {
        match plane {
            0 => (self.quantizer, self.steps),
            _ => self.chroma,
        }
    }

    /// [`Search::trial`] with the DCT both ways, the levels made by `quick` straight from
    /// the samples.
    pub(super) fn quick_trial(
        &mut self,
        quick: &Quick,
        (plane, x, y, tx): (usize, usize, usize, usize),
        pred: &[u16],
        source: &[u16],
    ) -> Trial {
        let mut levels = vec![0; pred.len()];
        let (_, steps) = self.levels_in(plane);
        let room = &mut self.scratch.forward;
        let made = quick.levels((source, pred), tx, &steps, &mut levels, room);
        let levels = (levels, made.end, made.rows);
        self.tried((plane, x, y, tx), DCT_DCT, (pred, source), levels)
    }
}
