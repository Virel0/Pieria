//! AV1's decode structures from `va/va_dec_av1.h` (libva 2.24.1, under the notice in `ffi.rs`;
//! the file carries "Copyright (c) 2019 Intel Corporation"). The bit fields C packs into an
//! integer are that integer here, built by `crate::av1`, from the lowest bit up in the order
//! declared. The anchor frame list, a pointer only large-scale tile decoding uses, is a `u64`
//! here: the same size and alignment on 64-bit targets, and always zero (null).

use std::mem::{offset_of, size_of};

use super::Id;

/// `VASegmentationStructAV1`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Segmentation {
    pub segment_info_fields: u32,
    pub feature_data: [[i16; 8]; 8],
    pub feature_mask: [u8; 8],
    pub va_reserved: [u32; 4],
}

/// `VAFilmGrainStructAV1`. Pieria leaves film grain out, so this stays zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FilmGrain {
    pub film_grain_info_fields: u32,
    pub grain_seed: u16,
    pub num_y_points: u8,
    pub point_y_value: [u8; 14],
    pub point_y_scaling: [u8; 14],
    pub num_cb_points: u8,
    pub point_cb_value: [u8; 10],
    pub point_cb_scaling: [u8; 10],
    pub num_cr_points: u8,
    pub point_cr_value: [u8; 10],
    pub point_cr_scaling: [u8; 10],
    pub ar_coeffs_y: [i8; 24],
    pub ar_coeffs_cb: [i8; 25],
    pub ar_coeffs_cr: [i8; 25],
    pub cb_mult: u8,
    pub cb_luma_mult: u8,
    pub cb_offset: u16,
    pub cr_mult: u8,
    pub cr_luma_mult: u8,
    pub cr_offset: u16,
    pub va_reserved: [u32; 4],
}

impl FilmGrain {
    /// No film grain.
    pub(crate) const NONE: Self = Self {
        film_grain_info_fields: 0,
        grain_seed: 0,
        num_y_points: 0,
        point_y_value: [0; 14],
        point_y_scaling: [0; 14],
        num_cb_points: 0,
        point_cb_value: [0; 10],
        point_cb_scaling: [0; 10],
        num_cr_points: 0,
        point_cr_value: [0; 10],
        point_cr_scaling: [0; 10],
        ar_coeffs_y: [0; 24],
        ar_coeffs_cb: [0; 25],
        ar_coeffs_cr: [0; 25],
        cb_mult: 0,
        cb_luma_mult: 0,
        cb_offset: 0,
        cr_mult: 0,
        cr_luma_mult: 0,
        cr_offset: 0,
        va_reserved: [0; 4],
    };
}

/// `VAWarpedMotionParamsAV1`; `wmtype` is the `VAAV1TransformationType` enum's value.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WarpedMotion {
    pub wmtype: i32,
    pub wmmat: [i32; 8],
    pub invalid: u8,
    pub va_reserved: [u32; 4],
}

/// `VADecPictureParameterBufferAV1`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureParameterBuffer {
    pub profile: u8,
    pub order_hint_bits_minus_1: u8,
    pub bit_depth_idx: u8,
    pub matrix_coefficients: u8,
    pub seq_info_fields: u32,
    pub current_frame: Id,
    pub current_display_picture: Id,
    pub anchor_frames_num: u8,
    pub anchor_frames_list: u64,
    pub frame_width_minus1: u16,
    pub frame_height_minus1: u16,
    pub output_frame_width_in_tiles_minus_1: u16,
    pub output_frame_height_in_tiles_minus_1: u16,
    pub ref_frame_map: [Id; 8],
    pub ref_frame_idx: [u8; 7],
    pub primary_ref_frame: u8,
    pub order_hint: u8,
    pub seg_info: Segmentation,
    pub film_grain_info: FilmGrain,
    pub tile_cols: u8,
    pub tile_rows: u8,
    pub width_in_sbs_minus_1: [u16; 63],
    pub height_in_sbs_minus_1: [u16; 63],
    pub tile_count_minus_1: u16,
    pub context_update_tile_id: u16,
    pub pic_info_fields: u32,
    pub superres_scale_denominator: u8,
    pub interp_filter: u8,
    pub filter_level: [u8; 2],
    pub filter_level_u: u8,
    pub filter_level_v: u8,
    pub loop_filter_info_fields: u8,
    pub ref_deltas: [i8; 8],
    pub mode_deltas: [i8; 2],
    pub base_qindex: u8,
    pub y_dc_delta_q: i8,
    pub u_dc_delta_q: i8,
    pub u_ac_delta_q: i8,
    pub v_dc_delta_q: i8,
    pub v_ac_delta_q: i8,
    pub qmatrix_fields: u16,
    pub mode_control_fields: u32,
    pub cdef_damping_minus_3: u8,
    pub cdef_bits: u8,
    pub cdef_y_strengths: [u8; 8],
    pub cdef_uv_strengths: [u8; 8],
    pub loop_restoration_fields: u16,
    pub wm: [WarpedMotion; 7],
    pub va_reserved: [u32; 8],
}

/// `VASliceParameterBufferAV1`: one tile.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SliceParameterBuffer {
    pub slice_data_size: u32,
    pub slice_data_offset: u32,
    pub slice_data_flag: u32,
    pub tile_row: u16,
    pub tile_column: u16,
    pub tg_start: u16,
    pub tg_end: u16,
    pub anchor_frame_idx: u8,
    pub tile_idx_in_tile_list: u16,
    pub va_reserved: [u32; 4],
}

const _: () = {
    assert!(size_of::<Segmentation>() == 156);
    assert!(offset_of!(Segmentation, feature_mask) == 132);
    assert!(size_of::<FilmGrain>() == 176);
    assert!(offset_of!(FilmGrain, ar_coeffs_y) == 77);
    assert!(offset_of!(FilmGrain, cb_offset) == 154);
    assert!(offset_of!(FilmGrain, va_reserved) == 160);
    assert!(size_of::<WarpedMotion>() == 56);
    assert!(offset_of!(WarpedMotion, invalid) == 36);
    assert!(size_of::<PictureParameterBuffer>() == 1160);
    assert!(offset_of!(PictureParameterBuffer, current_frame) == 8);
    assert!(offset_of!(PictureParameterBuffer, anchor_frames_list) == 24);
    assert!(offset_of!(PictureParameterBuffer, frame_width_minus1) == 32);
    assert!(offset_of!(PictureParameterBuffer, ref_frame_map) == 40);
    assert!(offset_of!(PictureParameterBuffer, primary_ref_frame) == 79);
    assert!(offset_of!(PictureParameterBuffer, seg_info) == 84);
    assert!(offset_of!(PictureParameterBuffer, film_grain_info) == 240);
    assert!(offset_of!(PictureParameterBuffer, tile_cols) == 416);
    assert!(offset_of!(PictureParameterBuffer, height_in_sbs_minus_1) == 544);
    assert!(offset_of!(PictureParameterBuffer, context_update_tile_id) == 672);
    assert!(offset_of!(PictureParameterBuffer, pic_info_fields) == 676);
    assert!(offset_of!(PictureParameterBuffer, loop_filter_info_fields) == 686);
    assert!(offset_of!(PictureParameterBuffer, mode_deltas) == 695);
    assert!(offset_of!(PictureParameterBuffer, v_ac_delta_q) == 702);
    assert!(offset_of!(PictureParameterBuffer, qmatrix_fields) == 704);
    assert!(offset_of!(PictureParameterBuffer, mode_control_fields) == 708);
    assert!(offset_of!(PictureParameterBuffer, cdef_uv_strengths) == 722);
    assert!(offset_of!(PictureParameterBuffer, loop_restoration_fields) == 730);
    assert!(offset_of!(PictureParameterBuffer, wm) == 732);
    assert!(offset_of!(PictureParameterBuffer, va_reserved) == 1124);
    assert!(size_of::<SliceParameterBuffer>() == 40);
    assert!(offset_of!(SliceParameterBuffer, anchor_frame_idx) == 20);
    assert!(offset_of!(SliceParameterBuffer, tile_idx_in_tile_list) == 22);
    assert!(offset_of!(SliceParameterBuffer, va_reserved) == 24);
};
