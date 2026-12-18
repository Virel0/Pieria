//! What a VP9 stream signals of its colour, for the picture shader: each frame's colour
//! configuration (VP9 Bitstream & Decoding Process Specification v0.7, 6.2 and 7.2.2), coded in
//! key frames and intra-only frames and carried to the inter frames after them, and from the
//! container what VP9's headers leave out: the primaries and transfer, and the matrix where
//! `color_space` is unknown or, for BT.2020, whether its luminance is constant.

use pieria_headers::Colour as Described;
use pieria_headers::vp9::{self, ColorConfig, Frame};

use super::Stream;

/// H.273's code for what is unspecified.
const UNSPECIFIED: u8 = 2;

/// H.273's matrix codes for BT.2020's non-constant and constant luminance.
const BT2020_NCL: u8 = 9;
const BT2020_CL: u8 = 10;

/// A VP9 stream's colour as its frames go by: `pieria-headers`' reading of the stream, which
/// keeps the colour configuration in force as the decoder's own reading does, and the
/// container's colour description, if it has one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Vp9Colour {
    headers: vp9::Stream,
    /// The container's primaries, transfer and matrix, as H.273 numbers them.
    container: Option<[u8; 3]>,
}

impl Vp9Colour {
    /// A stream at its start, in a container whose colour description is `container`.
    pub(crate) fn new(container: Option<&pieria_probe::Colour>) -> Self {
        Self {
            headers: vp9::Stream::new(),
            container: container.map(|c| [c.primaries, c.transfer, c.matrix]),
        }
    }

    /// Takes in `chunk`, a frame or a superframe, telling `stream` the colour and height of each
    /// frame decoded from it. A frame that doesn't read is passed over, as the decoder says
    /// what's wrong with it; like the decoder's reading, this one then waits for a key frame.
    pub(crate) fn see(&mut self, chunk: &[u8], stream: &mut Stream) {
        let Ok(frames) = vp9::frames(chunk) else {
            self.headers.lose();
            return;
        };
        for data in frames {
            if let Ok(Some(Frame::Decode { header, .. })) = self.headers.frame(data) {
                let [_, height] = header.size;
                stream.sequence(Some(self.colour(&header.color)), 0, height);
            }
        }
    }

    /// The colour of frames of configuration `c`: its matrix and range, the container's
    /// primaries and transfer.
    fn colour(&self, c: &ColorConfig) -> Described {
        let [primaries, transfer, container] = self.container.unwrap_or([UNSPECIFIED; 3]);
        let matrix = match c.color_space {
            // CS_BT_601, and CS_SMPTE_170, whose matrix is BT.601's.
            1 | 3 => 6,
            2 => 1,
            4 => 7,
            // VP9 doesn't say which luminance BT.2020's is: the container's, else non-constant
            // (7.2.2's note).
            5 if container == BT2020_CL => BT2020_CL,
            5 => BT2020_NCL,
            vp9::CS_RGB => 0,
            // CS_UNKNOWN, signalled outside the bitstream, and CS_RESERVED.
            _ => container,
        };
        Described {
            primaries,
            transfer,
            matrix,
            full_range: c.color_range,
        }
    }
}

#[cfg(test)]
mod tests;
