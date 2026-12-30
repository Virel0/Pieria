//! HEVC's headers (ITU-T H.265): what a probe needs from a sequence parameter set
//! ([`parse_sps`]), and what a decoder handing the slice data to a GPU needs from the
//! bitstream: NAL unit headers, video, sequence and picture parameter sets in full, slice
//! segment headers (clauses 7.3 and 7.4, and annex E), picture order counts (8.3.1), and the
//! decoded picture buffer with reference picture sets and lists ([`Dpb`], 8.3.2 to 8.3.4 and
//! C.5.2).

use pieria_core::Error;

use crate::{Colour, invalid};

mod dpb;
mod hrd;
mod poc;
mod pps;
mod ptl;
mod rps;
mod scaling;
mod slice;
mod sps;
mod unit;
mod usability;
mod vps;

#[cfg(test)]
mod build;

pub use dpb::{
    Dpb, ListEntry, MOST_SLOTS, Output, Picture, RefLists, RefPicSet, Reference, Skipping,
    slot_count,
};
pub use hrd::{CpbSchedule, Hrd, HrdSubLayer};
pub use poc::PicOrderCntState;
pub use pps::{
    ChromaQpOffsetList, Deblocking, Pps, PpsRangeExtension, Tiles, parse_picture, picture_ids,
};
pub use ptl::{Profile, ProfileTierLevel, SubLayer};
pub use rps::{InterRps, RpsEntry, ShortTermRps};
pub use scaling::ScalingLists;
pub use slice::{
    LongTermPic, PredWeight, PredWeightTable, SliceHeader, SliceType, parse_slice_header,
    slice_pps_id,
};
pub use sps::{
    LongTermRefPicSps, Pcm, Sps, SpsRangeExtension, SubLayerOrdering, parse_sequence, sequence_id,
    signal_place,
};
pub use unit::{NalHeader, nal_header};
pub use usability::{BitstreamRestriction, SignalType, Timing, Vui};
pub use vps::{Vps, VpsHrd, VpsTiming, parse_video, video_id};

/// What an HEVC sequence parameter set says about the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HevcSps {
    /// The profile space (0 for every profile H.265 defines).
    pub profile_space: u8,
    /// Whether the level is in the High tier.
    pub high_tier: bool,
    /// The profile: 1 Main, 2 Main 10, 3 Main Still Picture, 4 range extensions…
    pub profile_idc: u8,
    /// The profiles the stream also conforms to, profile 0 in the top bit.
    pub compatibility_flags: u32,
    /// Whether the source is progressive, as the stream says.
    pub progressive_source: bool,
    /// Whether the source is interlaced, as the stream says.
    pub interlaced_source: bool,
    /// The level, times thirty: 153 is level 5.1.
    pub level_idc: u8,
    /// Its ID.
    pub id: u32,
    /// 0 monochrome, 1 4:2:0, 2 4:2:2, 3 4:4:4.
    pub chroma_format_idc: u32,
    /// Bits per luma sample.
    pub bit_depth_luma: u32,
    /// Bits per chroma sample.
    pub bit_depth_chroma: u32,
    /// Width of the pictures output, after the conformance window.
    pub width: u32,
    /// Height of the pictures output, after the conformance window.
    pub height: u32,
    /// The sample aspect ratio, if the VUI gives one.
    pub sample_aspect_ratio: Option<(u16, u16)>,
    /// Colour description and range, if the VUI gives them.
    pub colour: Option<Colour>,
    /// The VUI's `vui_num_units_in_tick` and `vui_time_scale`, if it gives them.
    pub timing: Option<(u32, u32)>,
    /// How many pictures may come before another in decoding but after it in output, for the
    /// highest sub-layer: `sps_max_num_reorder_pics`.
    pub max_num_reorder_pics: u32,
}

/// Whether the Annex B data `start` begins a picture decoding can start from: an IRAP picture,
/// whose NAL unit types are 16 to 21 (BLA, IDR and CRA, table 7-1).
pub fn starts_keyframe(start: &[u8]) -> bool {
    crate::nal::annex_b(start).iter().any(|unit| {
        unit.first()
            .is_some_and(|b| (16..=21).contains(&((b >> 1) & 0x3F)))
    })
}

/// Reads the sequence parameter set in `nal`, a whole NAL unit with its two-byte header, for
/// what a probe reports. Unlike [`parse_sequence`], it keeps what it can read of values outside
/// H.265's ranges, which a decoder would refuse but which still leave the picture's size,
/// profile and colours to report, and stops quietly where the VUI goes wrong after its colours.
pub fn parse_sps(nal: &[u8]) -> Result<HevcSps, Error> {
    let s = sps::read_unchecked(nal)?;
    let (width, height) = s.cropped_size();
    let general = s.profile_tier_level.general;
    let vui = s.vui.clone().unwrap_or_default();
    Ok(HevcSps {
        profile_space: general.profile_space,
        high_tier: general.tier_flag,
        profile_idc: general.profile_idc,
        compatibility_flags: general.compatibility_flags,
        progressive_source: general.progressive_source,
        interlaced_source: general.interlaced_source,
        level_idc: s.profile_tier_level.general_level_idc,
        id: u32::from(s.sps_seq_parameter_set_id),
        chroma_format_idc: u32::from(s.chroma_format_idc),
        bit_depth_luma: u32::from(s.bit_depth_luma_minus8) + 8,
        bit_depth_chroma: u32::from(s.bit_depth_chroma_minus8) + 8,
        width,
        height,
        sample_aspect_ratio: vui.sample_aspect_ratio(),
        colour: vui.colour(),
        timing: vui.timing.map(|t| (t.num_units_in_tick, t.time_scale)),
        max_num_reorder_pics: u32::from(s.highest_ordering().max_num_reorder_pics),
    })
}

/// The size after the conformance window, whose offsets count chroma samples (table 6-1).
fn conformance(
    width: u32,
    height: u32,
    chroma_array_type: u32,
    [l, r, t, b]: [u64; 4],
) -> Result<(u32, u32), Error> {
    let (sub_width, sub_height) = match chroma_array_type {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let fit = |full: u32, unit: u64, a: u64, b: u64| {
        a.checked_add(b)
            .and_then(|sum| sum.checked_mul(unit))
            .and_then(|crop| u64::from(full).checked_sub(crop))
            .filter(|&size| size > 0)
            .and_then(|size| u32::try_from(size).ok())
            .ok_or(invalid("a conformance window that leaves no picture"))
    };
    Ok((fit(width, sub_width, l, r)?, fit(height, sub_height, t, b)?))
}

#[cfg(test)]
mod tests;
