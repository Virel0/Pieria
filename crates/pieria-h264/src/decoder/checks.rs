//! What the decoder checks of a sequence, a picture and a slice before decoding them: what it
//! refuses, where a picture starts, what part of it is put out, and how much memory its
//! pictures may take.

use pieria_headers::h264::{SliceHeader, SliceKind as HeaderKind, Sps, dpb_frames, level_frames};

use crate::error::{DecodeError, unsupported};
use crate::frame::sample_bytes;
use crate::output::Crop;

/// Refuses a sequence the decoder doesn't decode: profiles other than Baseline, Main, High and
/// High 10 (with their intra-only forms), chroma formats other than 4:2:0, more than 10 bits,
/// luma and chroma of different depths, and lossless macroblocks. A High 4:2:2 stream may hold
/// 4:2:0 pictures (A.2.6), which are High 10's.
pub(super) fn check_format(sps: &Sps) -> Result<(), DecodeError> {
    match sps.profile_idc {
        66 | 77 | 100 | 110 => {}
        88 => return Err(unsupported("H.264 Extended profile")),
        122 if sps.chroma_format_idc < 2 => {}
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
    let (luma, chroma) = (sps.bit_depth_luma_minus8, sps.bit_depth_chroma_minus8);
    if luma > 2 || chroma > 2 {
        return Err(unsupported("H.264 above 10 bits"));
    }
    if luma != chroma {
        return Err(unsupported("H.264 luma and chroma of different bit depths"));
    }
    if sps.profile_idc <= 100 && luma != 0 {
        return Err(unsupported("H.264 above 8 bits"));
    }
    // High 10 and High 4:2:2 don't allow it (A.2.5, A.2.6).
    if sps.profile_idc > 100 && sps.qpprime_y_zero_transform_bypass {
        return Err(unsupported("H.264 lossless macroblocks"));
    }
    Ok(())
}

/// The bits per sample of a sequence [`check_format`] lets through.
pub(super) fn bits_of(sps: &Sps) -> u32 {
    8 + u32::from(sps.bit_depth_luma_minus8)
}

/// Refuses slices of what the decoder doesn't decode: SP and SI slices.
pub(super) fn check_slice(slice: &SliceHeader) -> Result<(), DecodeError> {
    if matches!(slice.kind(), HeaderKind::Sp | HeaderKind::Si) {
        return Err(unsupported("H.264 SP and SI slices"));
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

/// The samples of a macroblock.
const SAMPLES_PER_MB: u64 = 384;

/// The bytes a stored picture holds per macroblock beside its samples: its vectors, reference
/// indices, pictures referred to and whether it is a field macroblock.
const BYTES_PER_MB: u64 = 16 * 8 + 4 * (2 + 8) + 1;

/// The bytes per macroblock the decoder holds once beside its pictures: the picture being
/// decoded's grids (each macroblock's record, coefficient counts, intra modes, vector
/// differences, and which of them are bare) and the frame handed on, of `bits` bits per sample.
fn once_per_mb(bits: u32) -> u64 {
    let record = std::mem::size_of::<crate::picture::MbInfo>() as u64;
    record + 16 + 8 + 16 + 16 * 4 + 1 + SAMPLES_PER_MB * sample_bytes(bits)
}

/// [`bytes_of`] at 8 bits.
#[cfg(test)]
pub(super) fn bytes_needed(mbs: u64, frames: usize) -> u64 {
    bytes_of(8, mbs, frames)
}

/// The bytes the decoder holds for pictures of `bits` bits and `mbs` macroblocks with `frames` in the decoded
/// picture buffer: those frames, the picture being decoded and the grey stand-in, each with its
/// planes and motion, and what it holds once beside them.
pub(super) fn bytes_of(bits: u32, mbs: u64, frames: usize) -> u64 {
    let each = SAMPLES_PER_MB * sample_bytes(bits) + BYTES_PER_MB;
    let pictures = (frames as u64 + 2).saturating_mul(mbs.saturating_mul(each));
    pictures.saturating_add(mbs.saturating_mul(once_per_mb(bits)))
}

/// How many of the limits' largest allocations the decoder's pictures may take together.
const BUDGET: u64 = 16;

/// The decoded picture buffer's frames under `sps` if they, with everything else the decoder
/// holds for its pictures ([`bytes_of`]), fit within [`BUDGET`] allocations of `limits`: None where the sequence's
/// own size fits, else the level's (`level_frames`), the buffer to be held to that. Refused
/// (`Error::TooLarge`) where neither fits, as a stream can ask for 16 frames of the largest
/// picture each allocation allows.
pub(super) fn frame_budget(
    sps: &Sps,
    limits: &pieria_core::Limits,
) -> Result<Option<usize>, DecodeError> {
    let bits = bits_of(sps);
    let mbs = u64::from(sps.width_in_mbs()) * u64::from(sps.frame_height_in_mbs());
    let budget = limits.max_allocation.saturating_mul(BUDGET);
    // A sequence that may code fields can have a field's grids beside a frame's on a thread.
    let fields = if sps.frame_mbs_only {
        0
    } else {
        mbs.saturating_mul(once_per_mb(bits)) / 2
    };
    let fits = |frames: usize| bytes_of(bits, mbs, frames).saturating_add(fields) <= budget;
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
