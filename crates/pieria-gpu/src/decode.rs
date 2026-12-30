//! Decoding H.264, H.265, AV1, VC-1 and VP9 on a GPU, as plain values: [`Stream`] takes an
//! H.264 stream a NAL unit at a time and says what a GPU decoder must do with it, in order:
//! decode a picture into a slot ([`Job`]), or read a slot's picture out as the next in output
//! order; [`hevc::Stream`] does the same for H.265, [`av1::Stream`] for AV1 a temporal unit at
//! a time, [`vc1::Stream`] for VC-1 and [`vp9::Stream`] for VP9 a chunk at a time. Nothing here
//! calls Vulkan, so all of it is tested and fuzzed without a GPU; every value a job carries was
//! bounded here before it can reach a driver.
//!
//! Vulkan Video decodes a picture's slices on the GPU, but the application keeps H.264's decoded
//! picture buffer: which slot each picture goes into, which stored pictures it may refer to and
//! how they are marked, and when each picture is output. `pieria-headers`' [`Dpb`] does that,
//! and [`Stream`] joins it to the slices: it gathers each picture's slices (H.264 clause
//! 7.4.1.2.4), checks the stream is one the GPU path decodes, and lays the slices out as Vulkan
//! takes them, each after a start code.
//!
//! [`Dpb`]: pieria_headers::h264::Dpb

use std::sync::Arc;

use pieria_headers::h264::{Pps, RefLists, SliceHeader, Sps};

mod assembly;
pub mod av1;
mod error;
pub mod hevc;
mod stream;
pub mod vc1;
pub mod vp9;

pub use error::DecodeError;
pub use stream::Stream;

/// The format of an H.264 sequence of 4:2:0 pictures, as the GPU path's decoders give it once a
/// picture of it is decoded ([`Format`]). It checks nothing: a decoder on the processor takes
/// sequences of 9 and 10 bits, which the GPU path refuses, and refuses the rest itself.
pub fn h264_format(sps: &Sps) -> Format {
    assembly::described(sps)
}

/// The format of an H.265 sequence of 4:2:0 pictures at 8 or 10 bits, as the GPU path's
/// decoders give it once a picture of it is decoded ([`Format`]). It checks nothing: a decoder
/// on the processor takes such sequences of profiles the GPU path refuses, and refuses the
/// rest itself.
pub fn hevc_format(sps: &pieria_headers::hevc::Sps) -> Format {
    hevc::described(sps)
}

/// The format of an AV1 sequence of 4:2:0 or monochrome frames at 8 or 10 bits whose first frame
/// decoded has the header `first`, as the GPU path's decoders give it once that frame is decoded
/// ([`Format`]). It checks nothing: a decoder on the processor takes monochrome streams, which
/// the GPU path refuses, and refuses the rest itself.
pub fn av1_format(
    sequence: &pieria_headers::av1::SequenceHeader,
    first: &pieria_headers::av1::FrameHeader,
) -> Format {
    av1::described(sequence, first)
}

/// The format of a VP9 stream of 4:2:0 frames whose first frame decoded has the header `first`,
/// as the GPU path's decoders give it once that frame is decoded ([`Format`]). It checks nothing:
/// a decoder on the processor refuses what it doesn't decode itself.
pub fn vp9_format(first: &pieria_headers::vp9::FrameHeader) -> Format {
    vp9::described(first, first.size)
}

/// The largest picture parameter set ID, plus one.
pub const PPS_IDS: usize = 256;
/// The largest sequence parameter set ID, plus one.
pub const SPS_IDS: usize = 32;

/// The video coding standard a stream is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// H.264 (Advanced Video Coding).
    H264,
    /// H.265 (High Efficiency Video Coding).
    H265,
    /// AV1.
    Av1,
    /// VC-1 (SMPTE ST 421), decoded through VA-API and NVDEC only.
    Vc1,
    /// VP9.
    Vp9,
    /// MPEG-2 video, which nothing here decodes: `pieria-mpeg2` does, on the processor, and
    /// `pieria-vaapi` and `pieria-nvenc` with its jobs.
    Mpeg2,
    /// MPEG-4 Part 2 video (DivX's and Xvid's), which only `pieria-mpeg4` decodes, on the processor.
    Mpeg4,
    /// VP8, which only `pieria-vp8` decodes, on the processor.
    Vp8,
}

/// What a sequence fixes for the decoder: the profile and the sizes a GPU session is opened
/// for. A later sequence must fit the session the first one opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// The standard.
    pub codec: Codec,
    /// The profile decoded: H.264's `profile_idc` (66 Baseline, 77 Main or 100 High), the
    /// H.265 profile whose tools decode the stream (1 Main, 2 Main 10), AV1's `seq_profile`
    /// (0 Main), VC-1's profile as the sequence header's `PROFILE` codes it (0 Simple, 1
    /// Main, 3 Advanced), or VP9's `Profile` (0, or 2 for 10 bits).
    pub profile_idc: u8,
    /// H.264's `level_idc` (the level times ten, or 9 for level 1b), H.265's
    /// `general_level_idc` (the level times thirty), or AV1's `seq_level_idx` (0 for level 2.0,
    /// 4 for each level up, 31 for none), or VC-1's `LEVEL`; 0 for VP9, which codes none.
    pub level_idc: u8,
    /// Bits per sample, luma and chroma alike: 8, decoded as NV12, or 10, as P010.
    pub bit_depth: u8,
    /// The decoded size in samples: whole H.264 macroblocks, both fields for interlaced video;
    /// H.265's `pic_width_in_luma_samples` and `pic_height_in_luma_samples`; AV1's largest
    /// frame, `max_frame_width_minus_1` + 1 by `max_frame_height_minus_1` + 1; VP9's largest
    /// `FrameWidth` and `FrameHeight` so far.
    pub coded_extent: [u32; 2],
    /// The picture to output: its top-left sample, then its width and height, all even for
    /// H.264 and H.265. For AV1, the frame from 0, 0: `UpscaledWidth` by `FrameHeight`, which
    /// may be odd; for VP9, `FrameWidth` by `FrameHeight` likewise.
    pub crop: [u32; 4],
    /// Whether frames may be coded as macroblock pairs of fields (`frame_mbs_only_flag` clear).
    pub interlaced: bool,
    /// The slots the decoded picture buffer uses: its frames and the picture being decoded.
    pub slots: u8,
    /// The most stored pictures a picture may refer to, at least 1: H.264's
    /// `max_num_ref_frames`; H.265's `sps_max_dec_pic_buffering_minus1` of its highest sub-layer;
    /// AV1's 7; VP9's 3.
    pub references: u8,
}

/// What H.264 says of the picture being decoded, as `StdVideoDecodeH264PictureInfo` takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureInfo {
    /// `seq_parameter_set_id`.
    pub sps_id: u8,
    /// `pic_parameter_set_id`.
    pub pps_id: u8,
    /// Whether it is an IDR picture.
    pub idr: bool,
    /// Whether it is a reference picture (`nal_ref_idc` not 0).
    pub reference: bool,
    /// Whether every slice is intra.
    pub intra: bool,
    /// `frame_num`.
    pub frame_num: u16,
    /// `idr_pic_id`.
    pub idr_pic_id: u16,
    /// `TopFieldOrderCnt` and `BottomFieldOrderCnt`.
    pub order: [i32; 2],
}

/// A stored picture as a slot's `StdVideoDecodeH264ReferenceInfo` describes it. Pictures are
/// frames (field pictures are refused), so the field flags stay clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceInfo {
    /// `FrameNum` for a short-term reference, `LongTermFrameIdx` for a long-term one.
    pub frame_num: u16,
    /// `TopFieldOrderCnt` and `BottomFieldOrderCnt`; 0 where a frame inferred for a gap has
    /// none.
    pub order: [i32; 2],
    /// Whether it is a long-term reference.
    pub long_term: bool,
    /// Whether it is a frame inferred for a gap in `frame_num`, with no samples of its own.
    pub non_existing: bool,
}

/// A stored picture the picture being decoded may refer to, in its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotReference {
    /// The slot, below [`Format::slots`].
    pub slot: u8,
    /// What it holds.
    pub info: ReferenceInfo,
}

/// One picture to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The sequence's sizes.
    pub format: Format,
    /// The sequence parameter set it is decoded under. The stream replaces a set whose
    /// content changes, so the same `Arc` means the same set.
    pub sps: Arc<Sps>,
    /// The picture parameter set it is decoded under, likewise.
    pub pps: Arc<Pps>,
    /// The picture.
    pub picture: PictureInfo,
    /// The slot to decode it into, below [`Format::slots`].
    pub slot: u8,
    /// The slot's description once the picture is in it.
    pub setup: ReferenceInfo,
    /// Every stored reference, each in its own slot, none in [`Job::slot`]; at most
    /// [`Format::references`] of them.
    pub references: Vec<SlotReference>,
    /// The picture's slices, each a start code (`00 00 01`) and the whole NAL unit.
    pub bitstream: Vec<u8>,
    /// Where each slice's start code is in [`Job::bitstream`], in increasing order.
    pub slice_offsets: Vec<u32>,
    /// Each slice's header and reference lists, in the order of [`Job::slice_offsets`]: Vulkan
    /// reads the headers itself, VA-API takes them as values.
    pub slices: Vec<Slice>,
}

/// One slice of a picture, as a decoder that doesn't read slice headers itself takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// Its header.
    pub header: SliceHeader,
    /// Its reference lists, with slots for the pictures; empty where the decoded picture buffer
    /// couldn't build them, which counts as missing references.
    pub lists: RefLists,
}

impl Slice {
    /// The bytes it holds: itself, and its lists, list modifications, weights and marking
    /// operations, which a picture's slices are kept within the largest allocation by.
    pub fn footprint(&self) -> u64 {
        use std::mem::size_of_val;
        let h = &self.header;
        let marking = match &h.dec_ref_pic_marking {
            Some(pieria_headers::h264::RefPicMarking::Adaptive(ops)) => size_of_val(&ops[..]),
            _ => 0,
        };
        let weights = h
            .pred_weight_table
            .as_ref()
            .map_or(0, |t| size_of_val(&t.l0[..]) + size_of_val(&t.l1[..]));
        let bytes = size_of::<Self>()
            + size_of_val(&h.modifications_l0[..])
            + size_of_val(&h.modifications_l1[..])
            + weights
            + marking
            + size_of_val(&self.lists.l0[..])
            + size_of_val(&self.lists.l1[..]);
        bytes as u64
    }
}

/// What a GPU decoder must do next, with `J` the codec's picture to decode: [`Job`] for H.264,
/// [`hevc::Job`] for H.265, [`av1::Job`] for AV1, [`vc1::Job`] for VC-1, [`vp9::Job`] for VP9.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step<J = Job> {
    /// Decode a picture into its slot.
    Decode(Box<J>),
    /// Copy the picture in slot `from` into slot `to`, which holds a frame inferred for a gap
    /// in `frame_num` (H.264 clause 8.2.5.2): such a frame has no samples, and a picture
    /// referring to it, which H.264 forbids but lost pictures cause, then predicts from the last
    /// reference picture decoded before the gap. H.265 streams have none.
    Conceal {
        /// The slot of the last reference picture decoded.
        from: u8,
        /// The slot of the frame inferred.
        to: u8,
    },
    /// Read out the picture in a slot, the next in output order, before anything is decoded
    /// into that slot again.
    Output {
        /// The slot.
        slot: u8,
        /// Its `PicOrderCnt()`.
        order: i32,
        /// The tag the caller gave the unit the picture came from (`set_tag` on the stream):
        /// for H.264 and H.265, the unit holding the picture's first slice; for AV1, the
        /// temporal unit that shows it. `None` where no tag was given.
        tag: Option<u64>,
    },
}

/// A decoded picture, handed on in output order.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height, after cropping.
    pub size: [u32; 2],
    /// Its samples as NV12 at 8 bits: the luma plane, then Cb and Cr interleaved at half size
    /// (rounded up, for odd sizes), with no padding. At 10 bits, as P010: the same layout, each sample two bytes, little
    /// endian, in the top ten bits.
    pub data: &'a [u8],
    /// Its `PicOrderCnt()`; for AV1, its number among the frames shown, from 0.
    pub order: i32,
    /// The tag the caller gave the unit it came from (`set_tag`), as [`Step::Output`] carries
    /// it; `None` where no tag was given or the decoder keeps none.
    pub tag: Option<u64>,
}

/// What a stream held besides the pictures decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Pictures (AV1 frames) handed on to decode.
    pub pictures: u64,
    /// Slices skipped: unreadable, naming parameter sets the stream hadn't sent, or past the
    /// most a picture can have.
    pub skipped_slices: u64,
    /// Pictures the decoded picture buffer refused: those it refused to begin aren't decoded,
    /// and none of them is output. In AV1, temporal units dropped whole as unreadable.
    pub dropped_pictures: u64,
    /// Pictures H.265 leaves out: those before the stream's first IRAP picture, and the RASL
    /// pictures of an IRAP picture that starts a coded video sequence, which refer to pictures
    /// before it (clause 8.1.3). In AV1, frames before the first key frame, and those a random
    /// access at a key frame not shown passes over (7.6.3). None in H.264.
    pub skipped_pictures: u64,
    /// Slices whose reference lists name pictures that aren't there: lost, or before the
    /// picture the stream started at (in H.265, those clause 8.3.3 makes up). They are decoded
    /// all the same, as other decoders do.
    pub missing_references: u64,
    /// Redundant slices (`redundant_pic_cnt` above 0), which a decoder may leave out.
    pub redundant_slices: u64,
    /// AV1 frames put out without the film grain their header asks to add: the GPU path puts
    /// out frames as decoded (docs/decisions/gpu-av1-decode.md). None in H.264 and H.265.
    pub grain_left_out: u64,
}

#[cfg(test)]
mod tests;
