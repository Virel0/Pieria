//! MPEG-2's decode structures from `va/va.h` (libva 2.24.1, under the notice in `ffi.rs`). The
//! bit fields C packs into a `uint32_t` are a `u32` here, built by `crate::mpeg2`, from the lowest
//! bit up in the order declared, as a C compiler laid them out.

use std::mem::{offset_of, size_of};

use super::Id;

/// `VAPictureParameterBufferMPEG2`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PictureParameterBuffer {
    pub horizontal_size: u16,
    pub vertical_size: u16,
    pub forward_reference_picture: Id,
    pub backward_reference_picture: Id,
    pub picture_coding_type: i32,
    /// All four `f_code`s.
    pub f_code: i32,
    /// `intra_dc_precision` to `is_first_field`.
    pub picture_coding_extension: u32,
    pub va_reserved: [u32; 4],
}

/// `VAIQMatrixBufferMPEG2`, each matrix in zigzag order.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IqMatrixBuffer {
    pub load_intra_quantiser_matrix: i32,
    pub load_non_intra_quantiser_matrix: i32,
    pub load_chroma_intra_quantiser_matrix: i32,
    pub load_chroma_non_intra_quantiser_matrix: i32,
    pub intra_quantiser_matrix: [u8; 64],
    pub non_intra_quantiser_matrix: [u8; 64],
    pub chroma_intra_quantiser_matrix: [u8; 64],
    pub chroma_non_intra_quantiser_matrix: [u8; 64],
    pub va_reserved: [u32; 4],
}

/// `VASliceParameterBufferMPEG2`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SliceParameterBuffer {
    pub slice_data_size: u32,
    pub slice_data_offset: u32,
    pub slice_data_flag: u32,
    /// Where the first macroblock starts, in bits from the slice's data.
    pub macroblock_offset: u32,
    pub slice_horizontal_position: u32,
    pub slice_vertical_position: u32,
    pub quantiser_scale_code: i32,
    pub intra_slice_flag: i32,
    pub va_reserved: [u32; 4],
}

// The sizes and offsets a C compiler gives these structures from `va/va.h` on 64-bit targets.
const _: () = {
    assert!(size_of::<PictureParameterBuffer>() == 40);
    assert!(offset_of!(PictureParameterBuffer, forward_reference_picture) == 4);
    assert!(offset_of!(PictureParameterBuffer, picture_coding_type) == 12);
    assert!(offset_of!(PictureParameterBuffer, picture_coding_extension) == 20);
    assert!(size_of::<IqMatrixBuffer>() == 288);
    assert!(offset_of!(IqMatrixBuffer, intra_quantiser_matrix) == 16);
    assert!(offset_of!(IqMatrixBuffer, va_reserved) == 272);
    assert!(size_of::<SliceParameterBuffer>() == 48);
    assert!(offset_of!(SliceParameterBuffer, macroblock_offset) == 12);
    assert!(offset_of!(SliceParameterBuffer, va_reserved) == 32);
};
