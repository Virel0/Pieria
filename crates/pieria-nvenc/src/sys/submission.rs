//! What a picture is handed to NVDEC with.

use crate::ffi::cuvid::{
    Av1PicParams, CodecSpecific, H264PicParams, HevcPicParams, Mpeg2PicParams, Vc1PicParams,
    Vp9PicParams,
};
use crate::nvdec::{starts_inside, tiles_inside};

/// One picture for [`super::Nvdec::decode`], as `CUVIDPICPARAMS` takes it.
pub(crate) struct Submission<'a> {
    /// The surface to decode into, also the picture's index.
    pub(crate) slot: u8,
    /// The frame's width and height in macroblocks (`PicWidthInMbs`, `FrameHeightInMbs`).
    pub(crate) macroblocks: [u32; 2],
    /// Which field of the frame it is, or none for a whole one.
    pub(crate) field: Option<Field>,
    /// Whether it is kept as a reference, and whether it is intra coded.
    pub(crate) reference: bool,
    pub(crate) intra: bool,
    /// Its bitstream, and where each slice lies in it: for AV1's tiles, `slices` entries of
    /// two offsets each (the first byte and the byte after the last); for slices, one each (the
    /// first byte).
    pub(crate) bitstream: &'a [u8],
    pub(crate) slices: u32,
    pub(crate) offsets: &'a [u32],
    pub(crate) codec: Params,
}

/// A field picture's place in its frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Field {
    /// Whether it is the bottom field.
    pub(crate) bottom: bool,
    /// Whether the frame's other field was decoded before it.
    pub(crate) second: bool,
}

/// The codec's picture parameters.
pub(crate) enum Params {
    Av1(Box<Av1PicParams>),
    Vc1(Vc1PicParams),
    Vp9(Box<Vp9PicParams>),
    H264(Box<H264PicParams>),
    Hevc(Box<HevcPicParams>),
    Mpeg2(Box<Mpeg2PicParams>),
}

impl Submission<'_> {
    /// Whether where its slices lie is inside its bitstream.
    pub(super) fn inside(&self) -> bool {
        let length = self.bitstream.len();
        match self.codec {
            Params::Av1(_) => tiles_inside(self.offsets, self.slices, length),
            Params::Vc1(_)
            | Params::Vp9(_)
            | Params::H264(_)
            | Params::Hevc(_)
            | Params::Mpeg2(_) => starts_inside(self.offsets, self.slices, length),
        }
    }
}

impl Params {
    /// Them as `CUVIDPICPARAMS` holds them, the rest of the union zero.
    pub(super) fn specific(&self) -> CodecSpecific {
        let mut codec = CodecSpecific {
            reserved: [0; 1024],
        };
        match self {
            Self::Av1(av1) => codec.av1 = **av1,
            Self::Vc1(vc1) => codec.vc1 = *vc1,
            Self::Vp9(vp9) => codec.vp9 = **vp9,
            Self::H264(h264) => codec.h264 = **h264,
            Self::Hevc(hevc) => codec.hevc = **hevc,
            Self::Mpeg2(mpeg2) => codec.mpeg2 = **mpeg2,
        }
        codec
    }
}
