//! H.264's headers (ITU-T H.264, clauses 7.3 and 7.4): what a probe needs from a sequence
//! parameter set ([`parse_sps`]), and everything a decoder handing the slice data to a GPU needs
//! from the bitstream: sequence and picture parameter sets in full, slice headers, picture order
//! counts (clause 8.2.1), and the decoded picture buffer with its reference lists ([`Dpb`],
//! clauses 8.2.4, 8.2.5 and C.4).

use pieria_core::{Error, Limits};

use crate::{Colour, invalid};

#[cfg(test)]
mod build;
mod dpb;
mod poc;
mod pps;
mod scaling;
mod shown;
mod slice;
mod sps;
mod usability;

pub use dpb::{
    Dpb, ListEntry, MOST_SLOTS, Marking, Output, Picture, RefLists, Reference, Structure,
    dpb_frames, level_frames, slot_count,
};
pub use poc::{PicOrderCnt, PicOrderCntState};
pub use pps::{Pps, SliceGroupMap, SliceGroups, parse_picture, picture_ids};
pub use scaling::{ScalingLists, ScalingMatrix};
pub use shown::{Shown, Structures, shown_as_fields};
pub use slice::{
    ListModification, Mmco, PredWeight, PredWeightTable, RefPicMarking, SliceHeader, SliceKind,
    parse_slice_header, slice_pps_id,
};
pub use sps::{PicOrderCntType, Sps, parse_sequence, signal_place};
pub use usability::{BitstreamRestriction, CpbSchedule, Hrd, Timing, Vui};

/// What an H.264 sequence parameter set says about the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H264Sps {
    /// The profile: 66 Baseline, 77 Main, 100 High, 110 High 10…
    pub profile_idc: u8,
    /// The six constraint set flags, first in the top bit.
    pub constraint_flags: u8,
    /// The level, times ten: 40 is level 4.0.
    pub level_idc: u8,
    /// Its ID.
    pub id: u32,
    /// 0 monochrome, 1 4:2:0, 2 4:2:2, 3 4:4:4.
    pub chroma_format_idc: u32,
    /// Bits per luma sample.
    pub bit_depth_luma: u32,
    /// Bits per chroma sample.
    pub bit_depth_chroma: u32,
    /// Width of the pictures output, after cropping.
    pub width: u32,
    /// Height of the pictures output, after cropping.
    pub height: u32,
    /// Whether every picture is a frame: false means fields may be coded (interlace).
    pub frames_only: bool,
    /// The sample aspect ratio, if the VUI gives one.
    pub sample_aspect_ratio: Option<(u16, u16)>,
    /// Colour description and range, if the VUI gives them.
    pub colour: Option<Colour>,
    /// The VUI's `num_units_in_tick` and `time_scale`, if it gives them.
    pub timing: Option<(u32, u32)>,
    /// The VUI's `fixed_frame_rate_flag`: false where it gives no timing, or where the timing
    /// is only a clock for variable-rate pictures.
    pub fixed_frame_rate: bool,
    /// How many frames may come before another in decoding but after it in output: the VUI's
    /// `max_num_reorder_frames`, if its bitstream restriction gives it. Without one it's 0 where
    /// the rest of the set says so: in an all-intra profile (E.2.1), and where pictures are
    /// output in decoding order (`pic_order_cnt_type` 2, 8.2.1.3).
    pub max_num_reorder_frames: Option<u32>,
}

/// NAL unit types (table 7-1): an IDR picture's slice, and supplemental enhancement
/// information.
const IDR: u8 = 5;
const SEI: u8 = 6;
/// `constraint_set3_flag` among [`H264Sps::constraint_flags`].
const CONSTRAINT_SET3: u8 = 0x10;
/// The SEI payload type of a recovery point (annex D.1.8).
const RECOVERY_POINT: u64 = 6;

/// Whether the Annex B data `start` begins a picture decoding can start from: one with an IDR
/// slice, or with an SEI recovery point, as open-GOP streams mark their entry points. Only
/// the NAL units in `start` are looked at, so it should reach the picture's first slice.
pub fn starts_keyframe(start: &[u8]) -> bool {
    crate::nal::annex_b(start)
        .iter()
        .any(|unit| match unit.split_first() {
            Some((header, _)) if header & 0x1F == IDR => true,
            Some((header, payload)) if header & 0x1F == SEI => has_recovery_point(payload),
            _ => false,
        })
}

/// Whether an SEI NAL unit's payload holds a recovery point message (clause 7.3.2.3.1): each
/// message's type and size are runs of 255 then a last byte, summed.
fn has_recovery_point(payload: &[u8]) -> bool {
    let rbsp = crate::nal::rbsp(payload);
    let mut rest = rbsp.as_slice();
    while let Some(&first) = rest.first() {
        if first == 0x80 && rest.len() == 1 {
            return false; // the RBSP's trailing bits
        }
        let mut field = || {
            let mut value = 0u64;
            loop {
                let (&b, after) = rest.split_first()?;
                rest = after;
                value += u64::from(b);
                if b != 0xFF {
                    return Some(value);
                }
            }
        };
        let (Some(kind), Some(size)) = (field(), field()) else {
            return false;
        };
        if kind == RECOVERY_POINT {
            return true;
        }
        let Some(after) = usize::try_from(size).ok().and_then(|n| rest.get(n..)) else {
            return false;
        };
        rest = after;
    }
    false
}

/// Reads the sequence parameter set in `nal`, a whole NAL unit with its one-byte header, for
/// what a probe reports. Unlike [`parse_sequence`], it keeps what it can read of values outside
/// H.264's ranges, which a decoder would refuse but which still leave the picture's size,
/// profile and colours to report.
pub fn parse_sps(nal: &[u8]) -> Result<H264Sps, Error> {
    let s = sps::read(nal, &Limits::default(), sps::Ranges::Unchecked)?;
    let (width, height) = s.cropped_size();
    let all_intra = matches!(s.profile_idc, 44 | 86 | 100 | 110 | 122 | 244)
        && s.constraint_flags & CONSTRAINT_SET3 != 0;
    let in_order = all_intra || s.pic_order_cnt == sps::PicOrderCntType::FrameNum;
    let vui = s.vui.unwrap_or_default();
    Ok(H264Sps {
        profile_idc: s.profile_idc,
        constraint_flags: s.constraint_flags,
        level_idc: s.level_idc,
        id: u32::from(s.seq_parameter_set_id),
        chroma_format_idc: u32::from(s.chroma_format_idc),
        bit_depth_luma: u32::from(s.bit_depth_luma_minus8) + 8,
        bit_depth_chroma: u32::from(s.bit_depth_chroma_minus8) + 8,
        width,
        height,
        frames_only: s.frame_mbs_only,
        sample_aspect_ratio: vui.sample_aspect_ratio,
        colour: vui.colour,
        timing: vui.timing.map(|t| (t.num_units_in_tick, t.time_scale)),
        fixed_frame_rate: vui.timing.is_some_and(|t| t.fixed_frame_rate),
        max_num_reorder_frames: vui
            .restriction
            .map(|r| r.max_num_reorder_frames)
            .or(in_order.then_some(0)),
    })
}

/// The output size after cropping (equations 7-19 to 7-24, with table 6-1's subsampling).
fn size(
    width_mbs: u32,
    height_units: u32,
    frames_only: bool,
    chroma_array_type: u32,
    [left, right, top, bottom]: [u64; 4],
) -> Result<(u32, u32), Error> {
    let field_factor = if frames_only { 1 } else { 2 };
    let (sub_width, sub_height) = match chroma_array_type {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let (crop_x, crop_y) = if chroma_array_type == 0 {
        (1, field_factor)
    } else {
        (sub_width, sub_height * field_factor)
    };
    let width = u64::from(width_mbs) * 16;
    let height = u64::from(height_units) * field_factor * 16;
    let cropped = |full: u64, unit: u64, a: u64, b: u64| {
        a.checked_add(b)
            .and_then(|sum| sum.checked_mul(unit))
            .and_then(|crop| full.checked_sub(crop))
            .filter(|&size| size > 0)
            .and_then(|size| u32::try_from(size).ok())
            .ok_or(invalid("cropping that leaves no picture"))
    };
    Ok((
        cropped(width, crop_x, left, right)?,
        cropped(height, crop_y, top, bottom)?,
    ))
}

#[cfg(test)]
mod tests;
