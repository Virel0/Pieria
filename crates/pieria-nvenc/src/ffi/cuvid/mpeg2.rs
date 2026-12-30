// Translated by hand from the same `dynlink_cuviddec.h`, under the notice in `cuvid.rs`.

//! `CUVIDMPEG2PICPARAMS`, its matrices in raster order.

use std::mem::{align_of, offset_of, size_of};

/// `CUVIDMPEG2PICPARAMS`, in the header's order.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mpeg2PicParams {
    pub forward_ref_idx: i32,
    pub backward_ref_idx: i32,
    pub picture_coding_type: i32,
    pub full_pel_forward_vector: i32,
    pub full_pel_backward_vector: i32,
    pub f_code: [[i32; 2]; 2],
    pub intra_dc_precision: i32,
    pub frame_pred_frame_dct: i32,
    pub concealment_motion_vectors: i32,
    pub q_scale_type: i32,
    pub intra_vlc_format: i32,
    pub alternate_scan: i32,
    pub top_field_first: i32,
    pub quant_matrix_intra: [u8; 64],
    pub quant_matrix_inter: [u8; 64],
}

// The size and offsets a C compiler gives the structure from the header.
const _: () = {
    assert!(size_of::<Mpeg2PicParams>() == 192 && align_of::<Mpeg2PicParams>() == 4);
    assert!(offset_of!(Mpeg2PicParams, picture_coding_type) == 8);
    assert!(offset_of!(Mpeg2PicParams, f_code) == 20);
    assert!(offset_of!(Mpeg2PicParams, intra_dc_precision) == 36);
    assert!(offset_of!(Mpeg2PicParams, top_field_first) == 60);
    assert!(offset_of!(Mpeg2PicParams, quant_matrix_intra) == 64);
    assert!(offset_of!(Mpeg2PicParams, quant_matrix_inter) == 128);
};
