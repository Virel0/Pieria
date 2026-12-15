//! Decoding VC-1 on a GPU, as plain values: [`Stream`] takes a VC-1 stream and says what a GPU
//! decoder must do with it, as [`super::Stream`] does for H.264: decode a picture into a slot,
//! or read a slot's picture out as the next in output order.
//!
//! VA-API and NVDEC decode a picture's macroblocks from its data, but leave references and
//! output to the application, and VA-API takes the picture header as values. VC-1's are simple
//! (SMPTE ST 421:2013, clause 5.4): I and P pictures are anchors, each P picture refers to the
//! anchor before it and each B picture to the two around it, and a B picture is shown as soon
//! as it is decoded while an anchor waits for the next. [`Stream`] keeps the two anchors, reads
//! each picture header with `pieria-headers` and lays the picture's data out for the decoder.
//!
//! An Advanced profile stream comes as its units after their start codes, as annex E splits
//! it; a Simple or Main profile stream as annex L's sequence layer, then each frame as stored.

use pieria_headers::vc1::{Coding, PictureHeader};

use super::Step;

mod stream;

pub use stream::Stream;

/// The slots of the decoded picture buffer: the two anchors and a B picture.
pub const SLOTS: u8 = 3;

/// What an entry point says that a decoder takes besides the coding (Advanced profile).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Entry {
    /// `BROKEN_LINK`.
    pub broken_link: bool,
    /// `CLOSED_ENTRY`.
    pub closed_entry: bool,
    /// `RANGE_MAPY`, if given: the luma of the pictures put out is scaled by it (6.2.15).
    pub range_map_y: Option<u8>,
    /// `RANGE_MAPUV`, if given: the colour difference likewise (6.2.16).
    pub range_map_uv: Option<u8>,
}

/// Where one slice lies in a [`Job`]'s bitstream: the picture's first BDU, or a slice BDU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    /// Its start code, where it has one (Advanced profile); its first byte otherwise.
    pub start: u32,
    /// Its first byte after the start code, at which its header starts.
    pub offset: u32,
    /// Its length in bytes from `offset`, above 0.
    pub size: u32,
    /// Its header's length in bits, emulation prevention bytes taken out: where its
    /// macroblocks start.
    pub header_bits: u64,
    /// The same place counted in the bytes as stored, emulation prevention bytes kept.
    pub stored_header_bits: u64,
    /// The macroblock row it starts at: 0 for the picture's first BDU, else `SLICE_ADDR`.
    pub row: u16,
}

/// One picture to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The sequence's sizes: the session's largest picture ([`super::Format::coded_extent`])
    /// and this picture's ([`super::Format::crop`], from 0, 0).
    pub format: super::Format,
    /// The sequence's and entry point's flags it is decoded under, and its size.
    pub coding: Coding,
    /// What the entry point says besides.
    pub entry: Entry,
    /// Its picture header.
    pub header: PictureHeader,
    /// The slot to decode it into, below [`SLOTS`]: one no reference is in.
    pub slot: u8,
    /// The anchor a P picture refers to, or a B picture's earlier one; none for I and BI.
    pub forward: Option<u8>,
    /// A B picture's later anchor.
    pub backward: Option<u8>,
    /// Its data: an Advanced profile picture's BDUs, each with its start code, as stored; a
    /// Simple or Main profile frame as stored.
    pub bitstream: Vec<u8>,
    /// Its slices, in order, each inside [`Job::bitstream`]: at least one.
    pub slices: Vec<Slice>,
}

/// What a GPU decoder must do next with a VC-1 stream; it is never told to conceal. A skipped
/// picture, a copy of its anchor, isn't decoded: its anchor's slot is read out again.
pub type Vc1Step = Step<Job>;

/// Scales an 8-bit picture put out, NV12 of `size` samples, by the entry point's range
/// mapping (SMPTE ST 421:2013, clauses 6.2.15 and 6.2.16): each luma sample by `RANGE_MAPY`
/// and each colour difference sample by `RANGE_MAPUV`, where given, as
/// `clip((((v - 128) * (R + 9) + 4) >> 3) + 128)`. The pictures kept as references aren't
/// scaled (5.6), so this is done to each picture as it is copied out.
pub fn range_map(picture: &mut [u8], size: [u32; 2], [y, uv]: [Option<u8>; 2]) {
    let luma = size[0] as usize * size[1] as usize;
    let scale = |samples: &mut [u8], r: u8| {
        let r = i32::from(r) + 9;
        for v in samples {
            let mapped = (((i32::from(*v) - 128) * r + 4) >> 3) + 128;
            *v = u8::try_from(mapped.clamp(0, 255)).unwrap_or(u8::MAX);
        }
    };
    let (luma_plane, chroma_plane) = picture.split_at_mut(luma.min(picture.len()));
    if let Some(r) = y {
        scale(luma_plane, r);
    }
    if let Some(r) = uv {
        scale(chroma_plane, r);
    }
}

#[cfg(test)]
mod tests;
