//! The choices the allocation codes on its way, and the decoder's way of making them: reading
//! them from the frame.

use crate::range::RangeDecoder;

/// The choices the allocation codes on its way (4.3.3): read from the frame by a decoder,
/// made and written by an encoder, so both share the bits alike.
pub(in crate::celt) trait Choices {
    /// Whether band `j`, the highest still coded, is kept rather than skipped, with
    /// `band_bits` to spend over its `width` bins at `lm`.
    fn keep(&mut self, j: usize, band_bits: i32, width: i32, lm: usize) -> bool;
    /// The first band coded with intensity stereo, from `start` to `coded`.
    fn intensity(&mut self, start: usize, coded: usize) -> usize;
    /// Whether the channels are coded apart below the intensity band.
    fn dual_stereo(&mut self) -> bool;
}

impl Choices for RangeDecoder<'_> {
    fn keep(&mut self, _: usize, _: i32, _: i32, _: usize) -> bool {
        self.bit_logp(1)
    }

    fn intensity(&mut self, start: usize, coded: usize) -> usize {
        start + self.uint((coded + 1 - start) as u32) as usize
    }

    fn dual_stereo(&mut self) -> bool {
        self.bit_logp(1)
    }
}
