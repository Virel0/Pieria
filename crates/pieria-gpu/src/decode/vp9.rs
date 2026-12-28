//! Decoding VP9 on a GPU, as plain values: [`Stream`] takes a VP9 stream a chunk at a time, as a
//! container stores it, and says what a GPU decoder must do with it, as [`super::Stream`] does
//! for H.264: decode a frame into a slot, or read a slot's frame out as the next shown.
//!
//! VA-API and NVDEC decode a VP9 frame from its bytes, reading its compressed header and tiles
//! and keeping and adapting the probability contexts themselves, but take the uncompressed
//! header as values and leave the reference slots and output to the application.
//! `pieria-headers`' [`vp9::Stream`] reads each frame's headers against what earlier frames
//! left and places it in a slot of the decoded picture buffer; [`Stream`] splits superframes,
//! checks each frame is one the GPU path decodes and turns it into a job.
//!
//! [`vp9::Stream`]: pieria_headers::vp9::Stream

use pieria_headers::vp9::{FrameHeader, NUM_REF_FRAMES, REFS_PER_FRAME};

use super::Step;

mod stream;

pub use stream::Stream;
pub(super) use stream::described;

/// The slots of the decoded picture buffer: one for each of VP9's eight reference slots, and
/// the frame being decoded (`pieria_headers::vp9::MOST_SLOTS`).
pub const SLOTS: u8 = 9;
/// The references a frame names: `LAST_FRAME` to `ALTREF_FRAME`.
pub const REFERENCES: u8 = REFS_PER_FRAME as u8;

/// One frame to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The stream's sizes: the largest frame so far ([`super::Format::coded_extent`]) and this
    /// frame's ([`super::Format::crop`], from 0, 0).
    pub format: super::Format,
    /// Its headers, with the loop filter deltas and segmentation features in force.
    pub header: FrameHeader,
    /// The slot to decode it into, below [`SLOTS`]: one no reference slot holds.
    pub slot: u8,
    /// The slot of each of `LAST_FRAME` to `ALTREF_FRAME`, for an inter frame; none for an
    /// intra frame.
    pub names: Option<[u8; REFS_PER_FRAME]>,
    /// The slot of the frame each of VP9's eight reference slots holds before this frame, none
    /// where one holds nothing: what VA-API's `reference_frames` takes, all eight of them.
    pub pictures: [Option<u8>; NUM_REF_FRAMES],
    /// The frame's bytes, from its uncompressed header to its last tile.
    pub bitstream: Vec<u8>,
}

/// What a GPU decoder must do next with a VP9 stream; it is never told to conceal. A frame
/// shown is read out straight after it is decoded, before anything else is decoded, as its slot
/// may be decoded into next.
pub type Vp9Step = Step<Job>;

#[cfg(test)]
mod tests;
