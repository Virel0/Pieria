//! Opening the encoder before the first picture is there.

use super::super::encoders::{self, Choice, Shape, VideoEncoder};
use super::Encoding;

impl Encoding<'_> {
    /// The shape of pictures of `size` at `depth` bits.
    pub(super) fn shape(&self, (size, depth): ([u32; 2], u8)) -> Shape {
        Shape {
            size,
            depth,
            frame_rate: self.frame_rate,
            gop: self.gop,
            aspect: self.aspect,
        }
    }
}

/// NVENC where it is named, opened while the decoder starts for the shape the pictures should
/// have, with that shape: starting CUDA takes a tenth of a second. None where it doesn't open;
/// opening it once the first picture is there then says why.
pub(super) fn opened(encoding: &Encoding<'_>) -> Option<(Shape, Box<dyn VideoEncoder>)> {
    let wanted = &encoding.wanted;
    if (wanted.choice, encoding.settled) != (Choice::Nvenc, None) {
        return None;
    }
    let shape = encoding.shape(encoding.expected);
    let encoder = encoders::open_nvenc(wanted, &shape, wanted.device).ok()?;
    Some((shape, encoder))
}
