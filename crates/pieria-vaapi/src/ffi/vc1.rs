//! VC-1's decode structures from `va/va.h` (libva 2.24.1, under the notice in `ffi.rs`). The bit
//! fields C packs into a `uint32_t` are a `u32` here, built by `crate::vc1`, from the lowest bit
//! up in the order declared, as a C compiler laid them out.

use std::mem::{offset_of, size_of};

use super::Id;

/// `VAPictureParameterBufferVC1`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PictureParameterBuffer {
    pub forward_reference_picture: Id,
    pub backward_reference_picture: Id,
    pub inloop_decoded_picture: Id,
    /// `pulldown` to `profile`.
    pub sequence_fields: u32,
    pub coded_width: u16,
    pub coded_height: u16,
    /// `broken_link` to `loopfilter`.
    pub entrypoint_fields: u32,
    pub conditional_overlap_flag: u8,
    pub fast_uvmc_flag: u8,
    /// `luma_flag` to `chroma`.
    pub range_mapping_fields: u32,
    pub b_picture_fraction: u8,
    pub cbp_table: u8,
    pub mb_mode_table: u8,
    pub range_reduction_frame: u8,
    pub rounding_control: u8,
    pub post_processing: u8,
    pub picture_resolution_index: u8,
    pub luma_scale: u8,
    pub luma_shift: u8,
    /// `picture_type` to `intensity_compensation`.
    pub picture_fields: u32,
    /// `mv_type_mb` to `overflags`: which bitplanes are coded raw.
    pub raw_coding: u32,
    /// `bp_mv_type_mb` to `bp_overflags`: which bitplanes the bitplane buffer holds.
    pub bitplane_present: u32,
    /// `reference_distance_flag` to `reference_field_pic_indicator`.
    pub reference_fields: u32,
    /// `mv_mode` to `extended_dmv_range`.
    pub mv_fields: u32,
    /// `dquant` to `alt_pic_quantizer`.
    pub pic_quantizer_fields: u32,
    /// `variable_sized_transform_flag` to `intra_transform_dc_table`.
    pub transform_fields: u32,
    pub luma_scale2: u8,
    pub luma_shift2: u8,
    pub intensity_compensation_field: u8,
    pub va_reserved: [u32; 7],
}

/// `VASliceParameterBufferVC1`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SliceParameterBuffer {
    pub slice_data_size: u32,
    pub slice_data_offset: u32,
    pub slice_data_flag: u32,
    pub macroblock_offset: u32,
    pub slice_vertical_position: u32,
    pub va_reserved: [u32; 4],
}

// The sizes and offsets a C compiler gives these structures from `va/va.h` on 64-bit targets.
const _: () = {
    assert!(size_of::<PictureParameterBuffer>() == 104);
    assert!(offset_of!(PictureParameterBuffer, sequence_fields) == 12);
    assert!(offset_of!(PictureParameterBuffer, coded_width) == 16);
    assert!(offset_of!(PictureParameterBuffer, entrypoint_fields) == 20);
    assert!(offset_of!(PictureParameterBuffer, conditional_overlap_flag) == 24);
    assert!(offset_of!(PictureParameterBuffer, range_mapping_fields) == 28);
    assert!(offset_of!(PictureParameterBuffer, b_picture_fraction) == 32);
    assert!(offset_of!(PictureParameterBuffer, luma_shift) == 40);
    assert!(offset_of!(PictureParameterBuffer, picture_fields) == 44);
    assert!(offset_of!(PictureParameterBuffer, transform_fields) == 68);
    assert!(offset_of!(PictureParameterBuffer, luma_scale2) == 72);
    assert!(offset_of!(PictureParameterBuffer, intensity_compensation_field) == 74);
    assert!(offset_of!(PictureParameterBuffer, va_reserved) == 76);
    assert!(size_of::<SliceParameterBuffer>() == 36);
};
