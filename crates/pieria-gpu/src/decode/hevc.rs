//! Decoding H.265 on a GPU, as plain values: [`Stream`] takes an H.265 stream a NAL unit at a
//! time and says what a GPU decoder must do with it, as [`super::Stream`] does for H.264.
//!
//! Vulkan Video decodes a picture's slice segments, reading their headers itself, but takes
//! from the application the parameter sets, the picture's reference picture set as DPB slots
//! (ITU-T H.265 clause 8.3.2), the stored pictures and their marking, and leaves output order to
//! it. `pieria-headers`' [`Dpb`] keeps those, and [`Stream`] joins it to the slice segments: it
//! gathers each picture's segments, checks the stream is one the GPU path decodes, and lays the
//! segments out as Vulkan takes them, each after a start code.
//!
//! Pictures clause 8.3.3 makes up, where a stream starts at a CRA or BLA picture, have no
//! samples and were never decoded into their slots, so they are never handed to a driver. A
//! conforming stream never refers to one from a picture that is decoded (RASL pictures, which
//! could, are skipped), so they only keep their slots; where a stream refers to one anyway, or
//! to a picture that isn't stored, the picture is decoded from the stored picture nearest it in
//! output order instead (docs/decisions/gpu-hevc-decode.md).
//!
//! [`Dpb`]: pieria_headers::hevc::Dpb

use std::sync::Arc;

use pieria_headers::hevc::{Pps, RefLists, SliceHeader, Sps, Vps};

use super::{Format, Step};

mod assembly;
mod stream;

pub(super) use assembly::described;
pub use stream::Stream;

/// The largest video parameter set ID, plus one.
pub const VPS_IDS: usize = 16;
/// The largest sequence parameter set ID, plus one.
pub const SPS_IDS: usize = 16;
/// The largest picture parameter set ID, plus one.
pub const PPS_IDS: usize = 64;
/// The most pictures each of a picture's three current reference lists holds, as Vulkan's
/// `StdVideoDecodeH265PictureInfo` takes them (`STD_VIDEO_DECODE_H265_REF_PIC_SET_LIST_SIZE`).
pub const MOST_CURRENT: usize = 8;

/// What H.265 says of the picture being decoded, as `StdVideoDecodeH265PictureInfo` takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureInfo {
    /// `sps_video_parameter_set_id`.
    pub vps_id: u8,
    /// `pps_seq_parameter_set_id`.
    pub sps_id: u8,
    /// `slice_pic_parameter_set_id`.
    pub pps_id: u8,
    /// Whether it is an IRAP picture.
    pub irap: bool,
    /// Whether it is an IDR picture.
    pub idr: bool,
    /// `PicOrderCntVal`.
    pub poc: i32,
    /// `short_term_ref_pic_set_sps_flag`.
    pub short_term_ref_pic_set_sps: bool,
    /// The bits of the slice header's own `st_ref_pic_set( )`: `NumBitsForSTRefPicSetInSlice`.
    pub st_rps_bits: u16,
    /// `NumDeltaPocs[ RefRpsIdx ]` where the slice header's own set is predicted from another,
    /// else 0.
    pub num_delta_pocs_of_ref_rps_idx: u8,
    /// `RefPicSetStCurrBefore`, as slots, at most [`MOST_CURRENT`].
    pub st_curr_before: Vec<u8>,
    /// `RefPicSetStCurrAfter`, likewise.
    pub st_curr_after: Vec<u8>,
    /// `RefPicSetLtCurr`, likewise.
    pub lt_curr: Vec<u8>,
}

/// A stored picture in its slot, as `StdVideoDecodeH265ReferenceInfo` describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotReference {
    /// The slot, below [`Format::slots`].
    pub slot: u8,
    /// `PicOrderCntVal`.
    pub poc: i32,
    /// Whether it is marked "used for long-term reference".
    pub long_term: bool,
}

/// One picture to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The sequence's sizes.
    pub format: Format,
    /// The video parameter set it is decoded under. The stream replaces a set whose content
    /// changes, so the same `Arc` means the same set.
    pub vps: Arc<Vps>,
    /// The sequence parameter set, likewise.
    pub sps: Arc<Sps>,
    /// The picture parameter set, likewise.
    pub pps: Arc<Pps>,
    /// The picture.
    pub picture: PictureInfo,
    /// The slot to decode it into, below [`Format::slots`].
    pub slot: u8,
    /// Every stored picture decoded into a slot and used for reference, each in its own slot,
    /// none in [`Job::slot`]; at most [`Format::references`] of them. The slots of
    /// [`PictureInfo`]'s lists are all among them.
    pub references: Vec<SlotReference>,
    /// The picture's slice segments, each a start code (`00 00 01`) and the whole NAL unit.
    pub bitstream: Vec<u8>,
    /// Where each segment's start code is in [`Job::bitstream`], in increasing order.
    pub slice_offsets: Vec<u32>,
    /// Each segment's header and reference lists, in the order of [`Job::slice_offsets`]:
    /// Vulkan reads the headers itself, VA-API takes them as values.
    pub slices: Vec<Slice>,
}

/// One slice segment of a picture, as a decoder that doesn't read slice headers itself takes
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// Its header; a dependent segment's holds its slice's fields, as 7.4.7 infers them.
    pub header: SliceHeader,
    /// Its reference lists, with slots for the pictures.
    pub lists: RefLists,
}

/// What a GPU decoder must do next with an H.265 stream; it is never told to conceal.
pub type HevcStep = Step<Job>;

#[cfg(test)]
mod tests;
