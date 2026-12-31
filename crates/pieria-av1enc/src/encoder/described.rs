//! What an encoder says of its stream: the sequence header and the configuration record.

use super::Encoder;
use crate::obu::{self, Stream, kind};

impl Encoder {
    fn stream(&self) -> Stream {
        Stream {
            width: self.settings.width,
            height: self.settings.height,
            bit_depth: self.settings.bit_depth,
        }
    }

    /// The sequence header OBU's payload.
    pub(crate) fn header(&self) -> Vec<u8> {
        let with = (&self.signal, self.ordered);
        obu::sequence_header_with(&self.stream(), self.tools, self.level, with)
    }

    /// The sequence header OBU, as an AV1 configuration record's `configOBUs` carry it.
    pub fn sequence_header(&self) -> Vec<u8> {
        let mut out = Vec::new();
        obu::obu(kind::SEQUENCE_HEADER, &self.header(), &mut out);
        out
    }

    /// The AV1 configuration record MP4's `av1C` box and Matroska's `CodecPrivate` hold (AV1
    /// Codec ISO Media File Format Binding, 2.3.3): marker and version, the sequence header's
    /// profile, level, tier, bit depth and chroma format, no presentation delay, and the
    /// sequence header OBU as its `configOBUs`.
    pub fn config_record(&self) -> Vec<u8> {
        let high_bitdepth = u8::from(self.settings.bit_depth > 8);
        let level = self.level as u8;
        // seq_profile 0 and seq_level_idx_0 as the sequence header has it; seq_tier_0 0,
        // high_bitdepth, twelve_bit 0, monochrome 0, chroma_subsampling_x and _y 1,
        // chroma_sample_position.
        let depth_and_chroma = (high_bitdepth << 6) | 0b1100 | self.signal.chroma_position;
        let mut out = vec![0x81, level & 0x1f, depth_and_chroma, 0];
        out.extend_from_slice(&self.sequence_header());
        out
    }
}
