//! Decoding AV1 on a GPU, as plain values: [`Stream`] takes an AV1 stream a temporal unit at a
//! time and says what a GPU decoder must do with it, as [`super::Stream`] does for H.264: decode
//! a frame into a slot, or read a slot's frame out as the next shown.
//!
//! Vulkan Video decodes a frame's tiles, reading their data from the offsets it is given, but
//! takes from the application the sequence header, the frame header as values, the reference
//! frames as slots of its decoded picture buffer with what each keeps (its order hints, sign
//! biases and frame type), and leaves output to it. `pieria-headers`' [`av1::Stream`] keeps
//! those (AV1 specification 7.4, 7.20 and 7.21), and [`Stream`] turns its frames into jobs: it
//! checks the stream is one the GPU path decodes and lays each frame's OBUs out as Vulkan takes
//! them, from its frame header to its last tile, with each tile's offset and size in them.
//!
//! [`av1::Stream`]: pieria_headers::av1::Stream

use std::sync::Arc;

use pieria_headers::av1::{FrameHeader, NUM_REF_FRAMES, REFS_PER_FRAME, SequenceHeader};

use super::Step;

mod stream;

pub use stream::Stream;
pub(super) use stream::described;

/// The slots of the decoded picture buffer: one for each of AV1's eight reference slots, and
/// the frame being decoded (`pieria_headers::av1::MOST_SLOTS`).
pub const SLOTS: u8 = 9;
/// The references a frame names: `LAST_FRAME` to `ALTREF_FRAME`.
pub const REFERENCES: u8 = REFS_PER_FRAME as u8;

/// What a frame in a slot keeps, as `StdVideoDecodeAV1ReferenceInfo` describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceInfo {
    /// Its `frame_type`, as coded.
    pub frame_type: u8,
    /// Its `OrderHint`.
    pub order_hint: u8,
    /// Its `OrderHints` (`SavedOrderHints`), by reference frame, `INTRA_FRAME` at 0.
    pub saved_order_hints: [u8; 8],
    /// Its `RefFrameSignBias`, bit i for reference frame i.
    pub ref_frame_sign_bias: u8,
    /// Its `disable_frame_end_update_cdf`.
    pub disable_frame_end_update_cdf: bool,
    /// Its `segmentation_enabled`.
    pub segmentation_enabled: bool,
    /// Its `UpscaledWidth` and `FrameHeight`: the size of the picture in the slot.
    pub size: [u32; 2],
}

/// A frame a frame refers to, in its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotReference {
    /// The slot, below [`SLOTS`].
    pub slot: u8,
    /// What it holds.
    pub info: ReferenceInfo,
}

/// Where one tile's data lies in a [`Job`]'s bitstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileData {
    /// Its first byte, after its `tile_size_minus_1`.
    pub offset: u32,
    /// Its length in bytes, above 0.
    pub size: u32,
}

/// One frame to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The sequence's sizes: the session's largest frame ([`super::Format::coded_extent`]) and
    /// this frame's ([`super::Format::crop`], from 0, 0).
    pub format: super::Format,
    /// The sequence header it is decoded under. The stream replaces a header whose content
    /// changes, so the same `Arc` means the same header.
    pub sequence: Arc<SequenceHeader>,
    /// Its frame header.
    pub header: FrameHeader,
    /// The slot to decode it into, below [`SLOTS`]: one no reference slot holds.
    pub slot: u8,
    /// The slot's description once the frame is in it.
    pub setup: ReferenceInfo,
    /// The slot of each of `LAST_FRAME` to `ALTREF_FRAME`, for an inter frame; none for an
    /// intra frame.
    pub names: Option<[u8; REFS_PER_FRAME]>,
    /// Each slot of [`Job::names`] once, with what it holds; none is [`Job::slot`].
    pub references: Vec<SlotReference>,
    /// The slot of the frame each of AV1's eight reference slots holds before this frame, none
    /// where one holds nothing: what NVDEC's `ref_frame_map` takes, all eight of them.
    pub pictures: [Option<u8>; NUM_REF_FRAMES],
    /// Its OBUs, from its frame header OBU or frame OBU (at offset 0, Vulkan's
    /// `frameHeaderOffset`) to its last tile's last byte.
    pub bitstream: Vec<u8>,
    /// Its tiles, in raster order, each inside [`Job::bitstream`].
    pub tiles: Vec<TileData>,
}

/// What a GPU decoder must do next with an AV1 stream; it is never told to conceal. A frame
/// shown is read out straight after it is decoded, before anything else is decoded, as its slot
/// may be decoded into next.
pub type Av1Step = Step<Job>;

#[cfg(test)]
mod tests;
