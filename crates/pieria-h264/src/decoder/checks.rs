//! What the decoder checks of a sequence, a picture and a slice before decoding them: what it
//! refuses, where a picture starts, what part of it is put out, and how much memory its
//! pictures may take.

use pieria_headers::h264::{
    Pps, SliceHeader, SliceKind as HeaderKind, Sps, dpb_frames, level_frames,
};

use crate::error::{DecodeError, unsupported};
use crate::output::Crop;

/// Refuses a sequence the decoder doesn't decode: profiles other than Baseline, Main and High,
/// chroma formats other than 4:2:0, and more than 8 bits.
pub(super) fn check_format(sps: &Sps) -> Result<(), DecodeError> {
    match sps.profile_idc {
        66 | 77 | 100 => {}
        88 => return Err(unsupported("H.264 Extended profile")),
        110 => return Err(unsupported("H.264 High 10 profile")),
        122 => return Err(unsupported("H.264 High 4:2:2 profile")),
        244 | 44 => return Err(unsupported("H.264 High 4:4:4 profiles")),
        _ => {
            return Err(unsupported(
                "H.264 profiles other than Baseline, Main and High",
            ));
        }
    }
    match sps.chroma_format_idc {
        1 => {}
        0 => return Err(unsupported("H.264 monochrome (4:0:0)")),
        2 => return Err(unsupported("H.264 4:2:2")),
        _ => return Err(unsupported("H.264 4:4:4")),
    }
    if sps.bit_depth_luma_minus8 != 0 || sps.bit_depth_chroma_minus8 != 0 {
        return Err(unsupported("H.264 above 8 bits"));
    }
    Ok(())
}

/// Refuses slices of what the decoder doesn't decode: field pictures, MBAFF frames, and SP and
/// SI slices.
pub(super) fn check_slice(sps: &Sps, slice: &SliceHeader) -> Result<(), DecodeError> {
    if slice.field_pic {
        return Err(unsupported("H.264 field pictures (PAFF)"));
    }
    if sps.mb_adaptive_frame_field {
        return Err(unsupported("H.264 MBAFF frames"));
    }
    if matches!(slice.kind(), HeaderKind::Sp | HeaderKind::Si) {
        return Err(unsupported("H.264 SP and SI slices"));
    }
    Ok(())
}

/// Refuses CABAC slices whose context tables aren't yet checked against the specification's
/// text: `cabac_init_idc` 2, and 1 with the 8x8 transform.
pub(super) fn check_contexts(pps: &Pps, slice: &SliceHeader) -> Result<(), DecodeError> {
    let inter = matches!(slice.kind(), HeaderKind::P | HeaderKind::B);
    let unchecked =
        slice.cabac_init_idc == 2 || (slice.cabac_init_idc == 1 && pps.transform_8x8_mode);
    if pps.entropy_coding_mode && inter && unchecked {
        return Err(unsupported(
            "H.264 CABAC with cabac_init_idc 2, or 1 with the 8x8 transform",
        ));
    }
    Ok(())
}

/// Whether `slice` is the first of a new picture after `last`, the last slice read (7.4.1.2.4),
/// in a sequence with order counts of type `order_type`.
pub(super) fn starts_picture(last: &SliceHeader, slice: &SliceHeader, order_type: u8) -> bool {
    let reference_changes =
        last.nal_ref_idc != slice.nal_ref_idc && (last.nal_ref_idc == 0 || slice.nal_ref_idc == 0);
    let counts_change = match order_type {
        0 => {
            last.pic_order_cnt_lsb != slice.pic_order_cnt_lsb
                || last.delta_pic_order_cnt_bottom != slice.delta_pic_order_cnt_bottom
        }
        1 => last.delta_pic_order_cnt != slice.delta_pic_order_cnt,
        _ => false,
    };
    last.frame_num != slice.frame_num
        || last.pic_parameter_set_id != slice.pic_parameter_set_id
        || last.field_pic != slice.field_pic
        || (slice.field_pic && last.bottom_field != slice.bottom_field)
        || reference_changes
        || counts_change
        || last.idr != slice.idr
        || (last.idr && slice.idr && last.idr_pic_id != slice.idr_pic_id)
}

/// The bytes a stored picture holds per macroblock: its planes, and its vectors, reference
/// indices and pictures referred to.
const BYTES_PER_MB: u64 = 384 + 16 * 8 + 4 * (2 + 8);

/// The bytes per macroblock the decoder holds once beside its pictures: the picture being
/// decoded's grids (each macroblock's record, coefficient counts, intra modes, vector
/// differences) and the NV12 frame handed on.
fn once_per_mb() -> u64 {
    let record = std::mem::size_of::<crate::picture::MbInfo>() as u64;
    record + 16 + 8 + 16 + 16 * 4 + 384
}

/// The bytes the decoder holds for pictures of `mbs` macroblocks with `frames` in the decoded
/// picture buffer: those frames, the picture being decoded and the grey stand-in, each with its
/// planes and motion, and what it holds once beside them.
pub(super) fn bytes_needed(mbs: u64, frames: usize) -> u64 {
    let pictures = (frames as u64 + 2).saturating_mul(mbs.saturating_mul(BYTES_PER_MB));
    pictures.saturating_add(mbs.saturating_mul(once_per_mb()))
}

/// How many of the limits' largest allocations the decoder's pictures may take together.
const BUDGET: u64 = 16;

/// The decoded picture buffer's frames under `sps` if they, with everything else the decoder
/// holds for its pictures ([`bytes_needed`]), fit within [`BUDGET`] allocations of `limits`: None where the sequence's
/// own size fits, else the level's (`level_frames`), the buffer to be held to that. Refused
/// (`Error::TooLarge`) where neither fits, as a stream can ask for 16 frames of the largest
/// picture each allocation allows.
pub(super) fn frame_budget(
    sps: &Sps,
    limits: &pieria_core::Limits,
) -> Result<Option<usize>, DecodeError> {
    let mbs = u64::from(sps.width_in_mbs()) * u64::from(sps.frame_height_in_mbs());
    let budget = limits.max_allocation.saturating_mul(BUDGET);
    let fits = |frames: usize| bytes_needed(mbs, frames) <= budget;
    if fits(dpb_frames(sps)) {
        return Ok(None);
    }
    let frames = level_frames(sps);
    if fits(frames) {
        return Ok(Some(frames));
    }
    Err(DecodeError::Stream(pieria_core::Error::TooLarge {
        at: 0,
        limit: pieria_core::Limit::Allocation,
    }))
}

/// The output rectangle of a sequence's pictures (7-19 to 7-22, 4:2:0 crop units).
pub(super) fn crop_of(sps: &Sps) -> Crop {
    let (w, h) = sps.cropped_size();
    let [left, _, top, _] = sps.crop.unwrap_or([0; 4]);
    let unit_y = if sps.frame_mbs_only { 2 } else { 4 };
    [
        left as usize * 2,
        top as usize * unit_y,
        w as usize,
        h as usize,
    ]
}

#[cfg(test)]
mod tests;
