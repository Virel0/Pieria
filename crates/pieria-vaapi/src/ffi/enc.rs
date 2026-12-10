//! Encoding declarations shared by every codec, from `va/va.h` of libva 2.24.1 (the notice is in
//! `ffi.rs`): the attributes an encoder's config is asked and given, its buffer types, the
//! rate-control and packed-header parameters, and the coded buffer's segments.

use std::ffi::c_void;
use std::mem::{offset_of, size_of};

/// `VAConfigAttribType` values for encoding.
pub(crate) mod attrib {
    /// `VAConfigAttribRateControl`: `VA_RC_*` bits.
    pub(crate) const RATE_CONTROL: i32 = 5;
    /// `VAConfigAttribEncPackedHeaders`: `VA_ENC_PACKED_HEADER_*` bits.
    pub(crate) const PACKED_HEADERS: i32 = 10;
    /// `VAConfigAttribEncMaxRefFrames`: list 0's most in the low 16 bits, list 1's in the high.
    pub(crate) const MAX_REF_FRAMES: i32 = 13;
    /// `VAConfigAttribEncMaxSlices`.
    pub(crate) const MAX_SLICES: i32 = 14;
    /// `VAConfigAttribEncQualityRange`: how many quality levels, 1 or less for one.
    pub(crate) const QUALITY_RANGE: i32 = 21;
    /// `VAConfigAttribPredictionDirection`: `VA_PREDICTION_DIRECTION_*` bits.
    pub(crate) const PREDICTION_DIRECTION: i32 = 39;
}

/// `VA_RC_*`: rate-control modes.
pub(crate) mod rc {
    pub(crate) const CBR: u32 = 0x2;
    pub(crate) const VBR: u32 = 0x4;
    pub(crate) const CQP: u32 = 0x10;
}

/// `VA_ENC_PACKED_HEADER_*`: the headers the caller writes itself.
pub(crate) mod packed {
    pub(crate) const NONE: u32 = 0;
    pub(crate) const SEQUENCE: u32 = 0x1;
    pub(crate) const PICTURE: u32 = 0x2;
    pub(crate) const SLICE: u32 = 0x4;
}

/// `VAEncPackedHeaderType` values.
pub(crate) mod packed_type {
    pub(crate) const SEQUENCE: u32 = 1;
    pub(crate) const PICTURE: u32 = 2;
    pub(crate) const SLICE: u32 = 3;
}

/// `VA_PREDICTION_DIRECTION_*`.
pub(crate) mod prediction {
    pub(crate) const PREVIOUS: u32 = 0x1;
    pub(crate) const FUTURE: u32 = 0x2;
    pub(crate) const BI_NOT_EMPTY: u32 = 0x4;
}

/// `VABufferType` values for encoding.
pub(crate) mod buffer {
    pub(crate) const CODED: i32 = 21;
    pub(crate) const SEQUENCE_PARAMETER: i32 = 22;
    pub(crate) const PICTURE_PARAMETER: i32 = 23;
    pub(crate) const SLICE_PARAMETER: i32 = 24;
    pub(crate) const PACKED_HEADER_PARAMETER: i32 = 25;
    pub(crate) const PACKED_HEADER_DATA: i32 = 26;
    pub(crate) const MISC_PARAMETER: i32 = 27;
}

/// `VAEncMiscParameterType` values.
pub(crate) mod misc {
    pub(crate) const FRAME_RATE: u32 = 0;
    pub(crate) const RATE_CONTROL: u32 = 1;
    pub(crate) const HRD: u32 = 5;
    pub(crate) const QUALITY_LEVEL: u32 = 6;
}

/// `VA_CODED_BUF_STATUS_BAD_BITSTREAM`: the driver says the picture's bitstream is corrupt.
pub(crate) const CODED_BUF_STATUS_BAD_BITSTREAM: u32 = 0x8000;

/// `VAEncPackedHeaderParameterBuffer`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PackedHeaderParameter {
    /// `VAEncPackedHeaderType`.
    pub type_: u32,
    /// The data buffer's length in bits.
    pub bit_length: u32,
    /// Whether the data already has emulation prevention bytes.
    pub has_emulation_bytes: u8,
    pub va_reserved: [u32; 4],
}

/// `VAEncMiscParameterRateControl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MiscRateControl {
    pub bits_per_second: u32,
    pub target_percentage: u32,
    pub window_size: u32,
    pub initial_qp: u32,
    pub min_qp: u32,
    pub basic_unit_size: u32,
    /// `rc_flags`: bit 0 `reset`, bit 1 `disable_frame_skip`, bit 2 `disable_bit_stuffing`.
    pub rc_flags: u32,
    pub icq_quality_factor: u32,
    pub max_qp: u32,
    pub quality_factor: u32,
    pub target_frame_size: u32,
    pub va_reserved: [u32; 4],
}

/// `VAEncMiscParameterFrameRate`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MiscFrameRate {
    /// The numerator in the low 16 bits, the denominator in the high 16.
    pub framerate: u32,
    pub framerate_flags: u32,
    pub va_reserved: [u32; 4],
}

/// `VAEncMiscParameterHRD`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MiscHrd {
    pub initial_buffer_fullness: u32,
    pub buffer_size: u32,
    pub va_reserved: [u32; 4],
}

/// `VAEncMiscParameterBufferQualityLevel`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MiscQualityLevel {
    pub quality_level: u32,
    pub va_reserved: [u32; 4],
}

/// `VAEncMiscParameterBuffer` holding one parameter structure `T`: its `type` then the
/// structure, as the flexible array `data[]` lays it out (4-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Misc<T> {
    /// `VAEncMiscParameterType`.
    pub type_: u32,
    pub data: T,
}

/// `VACodedBufferSegment`: one element of the list a mapped coded buffer holds.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct CodedBufferSegment {
    /// The bytes at `buf`.
    pub size: u32,
    /// The bit at which the video data starts in `buf`.
    pub bit_offset: u32,
    /// `VA_CODED_BUF_STATUS_*` flags.
    pub status: u32,
    pub reserved: u32,
    pub buf: *mut c_void,
    /// The next segment, or null.
    pub next: *mut c_void,
    pub va_reserved: [u32; 4],
}

const _: () = {
    assert!(size_of::<PackedHeaderParameter>() == 28);
    assert!(offset_of!(PackedHeaderParameter, has_emulation_bytes) == 8);
    assert!(offset_of!(PackedHeaderParameter, va_reserved) == 12);
    assert!(size_of::<MiscRateControl>() == 60);
    assert!(offset_of!(MiscRateControl, rc_flags) == 24);
    assert!(offset_of!(MiscRateControl, icq_quality_factor) == 28);
    assert!(offset_of!(MiscRateControl, target_frame_size) == 40);
    assert!(size_of::<MiscFrameRate>() == 24);
    assert!(size_of::<MiscHrd>() == 24);
    assert!(size_of::<MiscQualityLevel>() == 20);
    assert!(offset_of!(Misc<MiscRateControl>, data) == 4);
    assert!(size_of::<Misc<MiscRateControl>>() == 4 + 60);
    assert!(size_of::<CodedBufferSegment>() == 48);
    assert!(offset_of!(CodedBufferSegment, buf) == 16);
    assert!(offset_of!(CodedBufferSegment, next) == 24);
    assert!(offset_of!(CodedBufferSegment, va_reserved) == 32);
};
