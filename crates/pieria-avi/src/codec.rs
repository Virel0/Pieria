//! What a stream's codec is, by the codes AVI names codecs with, and what its data says where
//! the file's index doesn't: whether a frame is a keyframe, and whether an MPEG-4 Part 2 chunk
//! holds more than one frame (DivX's "packed bitstream").
//!
//! The codes taken for each codec are those ffprobe names that codec in AVI files ffmpeg wrote
//! with them; MPEG-4 Part 2's frame layout was learned by observation too, as its specification
//! is a paid ISO standard (`docs/observations/avi.md`).

use crate::{Format, Stream, StreamKind};

/// A video codec, by a `BITMAPINFOHEADER`'s compression code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    /// H.264, in Annex B's byte stream.
    H264,
    /// HEVC.
    Hevc,
    /// MPEG-4 Part 2 (DivX, Xvid and others).
    Mpeg4Part2,
    /// MPEG-2 video, or MPEG-1, which its own data tells apart: files name either with any of the
    /// codes.
    Mpeg2,
    /// Motion JPEG: every frame a picture of its own.
    Mjpeg,
    /// Uncompressed pictures (`BI_RGB`, a code of zero).
    Uncompressed,
    /// Another codec.
    Other,
}

/// The codec the compression code `code` names, letters compared without case.
pub fn video_codec(code: [u8; 4]) -> VideoCodec {
    match &code.map(|b| b.to_ascii_uppercase()) {
        b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" => VideoCodec::H264,
        b"HEVC" | b"H265" | b"HEV1" | b"HVC1" => VideoCodec::Hevc,
        b"XVID" | b"DIVX" | b"DX50" | b"FMP4" | b"MP4V" | b"3IV2" | b"M4S2" | b"MP4S" | b"XVIX"
        | b"BLZ0" | b"DXGM" | b"RMP4" | b"SEDG" | b"UMP4" => VideoCodec::Mpeg4Part2,
        b"MPG2" | b"MPEG" | b"MPG1" | b"PIM1" => VideoCodec::Mpeg2,
        b"MJPG" | b"DMB1" | b"LJPG" | b"JPGL" => VideoCodec::Mjpeg,
        [0, 0, 0, 0] => VideoCodec::Uncompressed,
        _ => VideoCodec::Other,
    }
}

/// MPEG-4 Part 2's start code of a frame (a video object plane), after which the top two bits
/// say how it's coded: 0 intra, 1 predicted, 2 bidirectional (observed).
const VOP_START: [u8; 4] = [0, 0, 1, 0xB6];

/// Whether the data chunk `data` of `stream` is a frame decoding can start from, by its codec's
/// own data, for a file whose index doesn't say: an H.264 frame with an IDR slice or a recovery
/// point, an HEVC frame of an IRAP picture, an MPEG-4 Part 2 frame coded intra, any Motion
/// JPEG or uncompressed frame, and every chunk of a stream that isn't video. Video of other
/// codecs isn't told, and gives false.
pub fn is_keyframe(stream: &Stream, data: &[u8]) -> bool {
    let Format::Video(bitmap) = &stream.format else {
        return stream.kind != StreamKind::Video;
    };
    match video_codec(bitmap.compression) {
        VideoCodec::H264 => pieria_headers::h264::starts_keyframe(data),
        VideoCodec::Hevc => pieria_headers::hevc::starts_keyframe(data),
        VideoCodec::Mpeg4Part2 => vop_types(data).next() == Some(0),
        VideoCodec::Mjpeg | VideoCodec::Uncompressed => true,
        _ => false,
    }
}

/// How many MPEG-4 Part 2 frames the chunk `data` holds. More than one is DivX's "packed
/// bitstream", where a predicted frame and the bidirectional frame shown before it share a
/// chunk, and a nearly empty chunk follows in the second's place.
pub fn frames_in_chunk(data: &[u8]) -> usize {
    vop_types(data).count()
}

/// Whether the MPEG-4 Part 2 data `data` holds a bidirectional frame: one shown before a frame
/// that's decoded ahead of it.
pub fn holds_b_frame(data: &[u8]) -> bool {
    vop_types(data).any(|t| t == 2)
}

/// The coding type of each MPEG-4 Part 2 frame in `data`, in order.
fn vop_types(data: &[u8]) -> impl Iterator<Item = u8> + '_ {
    data.windows(5)
        .filter(|w| w.starts_with(&VOP_START))
        .filter_map(|w| w.get(4).map(|b| b >> 6))
}

#[cfg(test)]
mod tests;
