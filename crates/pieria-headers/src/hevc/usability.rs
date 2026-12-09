//! HEVC's video usability information (ITU-T H.265, annex E.2.1 and E.3.1), with the HRD
//! parameters it may carry.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::hrd::{self, Hrd};
use super::sps::Ranges;
use crate::vui::{EXTENDED_SAR, sample_aspect_ratio};
use crate::{Colour, byte, invalid, small};

/// The video usability information a sequence parameter set may end with, its fields as the
/// stream gives them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vui {
    /// `aspect_ratio_idc`, with `sar_width` and `sar_height` (0 unless it is 255,
    /// `Extended_SAR`), if `aspect_ratio_info_present_flag` is set.
    pub aspect_ratio: Option<(u8, u16, u16)>,
    /// `overscan_appropriate_flag`, if `overscan_info_present_flag` is set.
    pub overscan_appropriate: Option<bool>,
    /// The video signal type, if `video_signal_type_present_flag` is set.
    pub signal: Option<SignalType>,
    /// `chroma_sample_loc_type_top_field` and `_bottom_field`, 0 to 5, if given.
    pub chroma_sample_loc: Option<(u8, u8)>,
    /// `neutral_chroma_indication_flag`.
    pub neutral_chroma_indication: bool,
    /// `field_seq_flag`: each picture is a field.
    pub field_seq: bool,
    /// `frame_field_info_present_flag`.
    pub frame_field_info_present: bool,
    /// `def_disp_win_left_offset`, `_right_`, `_top_` and `_bottom_`, if
    /// `default_display_window_flag` is set.
    pub default_display_window: Option<[u32; 4]>,
    /// The timing information, if `vui_timing_info_present_flag` is set.
    pub timing: Option<Timing>,
    /// The bitstream restriction, if `bitstream_restriction_flag` is set.
    pub restriction: Option<BitstreamRestriction>,
}

/// The VUI's video signal type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalType {
    /// `video_format`, 0 to 7.
    pub video_format: u8,
    /// `video_full_range_flag`.
    pub video_full_range: bool,
    /// `colour_primaries`, `transfer_characteristics` and `matrix_coeffs`, if
    /// `colour_description_present_flag` is set.
    pub colour_description: Option<(u8, u8, u8)>,
}

/// The VUI's timing information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timing {
    /// `vui_num_units_in_tick`.
    pub num_units_in_tick: u32,
    /// `vui_time_scale`, in ticks per second.
    pub time_scale: u32,
    /// `vui_num_ticks_poc_diff_one_minus1`, if `vui_poc_proportional_to_timing_flag` is set.
    pub num_ticks_poc_diff_one_minus1: Option<u32>,
    /// The HRD parameters, if `vui_hrd_parameters_present_flag` is set.
    pub hrd: Option<Hrd>,
}

/// The VUI's bitstream restriction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitstreamRestriction {
    /// `tiles_fixed_structure_flag`.
    pub tiles_fixed_structure: bool,
    /// `motion_vectors_over_pic_boundaries_flag`.
    pub motion_vectors_over_pic_boundaries: bool,
    /// `restricted_ref_pic_lists_flag`.
    pub restricted_ref_pic_lists: bool,
    /// `min_spatial_segmentation_idc`, 0 to 4,095.
    pub min_spatial_segmentation_idc: u16,
    /// `max_bytes_per_pic_denom`, 0 to 16.
    pub max_bytes_per_pic_denom: u8,
    /// `max_bits_per_min_cu_denom`, 0 to 16.
    pub max_bits_per_min_cu_denom: u8,
    /// `log2_max_mv_length_horizontal`, 0 to 15.
    pub log2_max_mv_length_horizontal: u8,
    /// `log2_max_mv_length_vertical`, 0 to 15.
    pub log2_max_mv_length_vertical: u8,
}

impl Vui {
    /// The sample aspect ratio, if given and not unspecified.
    pub fn sample_aspect_ratio(&self) -> Option<(u16, u16)> {
        let (idc, width, height) = self.aspect_ratio?;
        sample_aspect_ratio(idc, width, height)
    }

    /// The colour description and range, if the signal type is given; unspecified (2) where
    /// it has no colour description.
    pub fn colour(&self) -> Option<Colour> {
        let s = self.signal?;
        let (primaries, transfer, matrix) = s.colour_description.unwrap_or((2, 2, 2));
        Some(Colour {
            primaries,
            transfer,
            matrix,
            full_range: s.video_full_range,
        })
    }
}

/// Reads `vui_parameters( )` for a sequence of `max_sub_layers_minus1` + 1 sub-layers. Unchecked,
/// a VUI that fails after its signal type is kept as far as it was read, for a probe.
pub(crate) fn read(
    r: &mut BitReader<'_>,
    max_sub_layers_minus1: u8,
    ranges: Ranges,
) -> Result<Vui, Error> {
    let mut v = Vui::default();
    if r.read_bit()? {
        let idc = byte(r)?;
        let (w, h) = if idc == EXTENDED_SAR {
            (sixteen(r)?, sixteen(r)?)
        } else {
            (0, 0)
        };
        v.aspect_ratio = Some((idc, w, h));
    }
    if r.read_bit()? {
        v.overscan_appropriate = Some(r.read_bit()?);
    }
    if r.read_bit()? {
        let video_format = u8::try_from(r.read_bits(3)?).unwrap_or(0);
        let video_full_range = r.read_bit()?;
        let colour_description = if r.read_bit()? {
            Some((byte(r)?, byte(r)?, byte(r)?))
        } else {
            None
        };
        v.signal = Some(SignalType {
            video_format,
            video_full_range,
            colour_description,
        });
    }
    match (rest(r, &mut v, max_sub_layers_minus1), ranges) {
        (Err(_), Ranges::Unchecked) => Ok(v),
        (result, _) => result.map(|()| v),
    }
}

/// The VUI after its signal type.
fn rest(r: &mut BitReader<'_>, v: &mut Vui, max_sub_layers_minus1: u8) -> Result<(), Error> {
    if r.read_bit()? {
        let top = upto(r.read_ue()?, 5, "a chroma sample location past 5")?;
        let bottom = upto(r.read_ue()?, 5, "a chroma sample location past 5")?;
        v.chroma_sample_loc = Some((top, bottom));
    }
    v.neutral_chroma_indication = r.read_bit()?;
    v.field_seq = r.read_bit()?;
    v.frame_field_info_present = r.read_bit()?;
    if r.read_bit()? {
        let mut window = [0; 4];
        for side in &mut window {
            *side = small(r.read_ue()?)?;
        }
        v.default_display_window = Some(window);
    }
    if r.read_bit()? {
        v.timing = Some(timing(r, max_sub_layers_minus1)?);
    }
    if r.read_bit()? {
        v.restriction = Some(BitstreamRestriction {
            tiles_fixed_structure: r.read_bit()?,
            motion_vectors_over_pic_boundaries: r.read_bit()?,
            restricted_ref_pic_lists: r.read_bit()?,
            min_spatial_segmentation_idc: u16::try_from(r.read_ue()?)
                .ok()
                .filter(|&v| v <= 4095)
                .ok_or(invalid("a spatial segmentation past 4,095"))?,
            max_bytes_per_pic_denom: upto(r.read_ue()?, 16, "a bytes per picture past 16")?,
            max_bits_per_min_cu_denom: upto(r.read_ue()?, 16, "a bits per coding unit past 16")?,
            log2_max_mv_length_horizontal: upto(r.read_ue()?, 15, "a motion vector past 2^15")?,
            log2_max_mv_length_vertical: upto(r.read_ue()?, 15, "a motion vector past 2^15")?,
        });
    }
    Ok(())
}

/// The VUI's timing information and HRD.
fn timing(r: &mut BitReader<'_>, max_sub_layers_minus1: u8) -> Result<Timing, Error> {
    let num_units_in_tick = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    let time_scale = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    let num_ticks_poc_diff_one_minus1 = if r.read_bit()? { Some(ticks(r)?) } else { None };
    let hrd = if r.read_bit()? {
        Some(hrd::read(r, true, max_sub_layers_minus1)?)
    } else {
        None
    };
    Ok(Timing {
        num_units_in_tick,
        time_scale,
        num_ticks_poc_diff_one_minus1,
        hrd,
    })
}

/// `vps_num_ticks_poc_diff_one_minus1` or `vui_num_ticks_poc_diff_one_minus1`: 0 to 2^32 − 2.
pub(crate) fn ticks(r: &mut BitReader<'_>) -> Result<u32, Error> {
    let v = small(r.read_ue()?)?;
    if v == u32::MAX {
        return Err(invalid("clock ticks per picture order count past 2^32"));
    }
    Ok(v)
}

/// A 16-bit field.
fn sixteen(r: &mut BitReader<'_>) -> Result<u16, Error> {
    Ok(u16::try_from(r.read_bits(16)?).unwrap_or(0))
}

/// A value of at most `max`.
fn upto(value: u64, max: u8, what: &'static str) -> Result<u8, Error> {
    u8::try_from(value)
        .ok()
        .filter(|&v| v <= max)
        .ok_or(invalid(what))
}
