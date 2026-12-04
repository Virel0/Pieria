//! H.264 sequence parameter sets (ITU-T H.264, clause 7.3.2.1.1, and the VUI of annex E up to
//! its timing information).

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::nal::rbsp;
use crate::{Colour, byte, invalid, small, vui};

/// The NAL unit type of a sequence parameter set.
const SPS: u8 = 7;

/// The profiles whose sequence parameter sets carry chroma format and bit depth (7.3.2.1.1).
const HIGH_PROFILES: [u8; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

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
}

/// Reads the sequence parameter set in `nal`, a whole NAL unit with its one-byte header.
pub fn parse_sps(nal: &[u8]) -> Result<H264Sps, Error> {
    let (&header, payload) = nal.split_first().ok_or(Error::Truncated { at: 0 })?;
    if header & 0x1F != SPS {
        return Err(invalid("a NAL unit that isn't a sequence parameter set"));
    }
    let data = rbsp(payload);
    let mut r = BitReader::new(&data);
    let profile_idc = byte(&mut r)?;
    let constraint_flags = byte(&mut r)? >> 2 << 2;
    let level_idc = byte(&mut r)?;
    let id = small(r.read_ue()?)?;
    let (mut chroma_format_idc, mut separate_planes, mut depth_luma, mut depth_chroma) =
        (1, false, 8, 8);
    if HIGH_PROFILES.contains(&profile_idc) {
        chroma_format_idc = small(r.read_ue()?)?;
        if chroma_format_idc == 3 {
            separate_planes = r.read_bit()?;
        }
        depth_luma = small(r.read_ue()?)?.saturating_add(8);
        depth_chroma = small(r.read_ue()?)?.saturating_add(8);
        r.skip_bits(1)?; // qpprime_y_zero_transform_bypass_flag
        if r.read_bit()? {
            scaling_lists(&mut r, chroma_format_idc)?;
        }
    }
    r.read_ue()?; // log2_max_frame_num_minus4
    picture_order(&mut r)?;
    r.read_ue()?; // max_num_ref_frames
    r.skip_bits(1)?; // gaps_in_frame_num_value_allowed_flag
    let width_mbs = small(r.read_ue()?)?.saturating_add(1);
    let height_units = small(r.read_ue()?)?.saturating_add(1);
    let frames_only = r.read_bit()?;
    if !frames_only {
        r.skip_bits(1)?; // mb_adaptive_frame_field_flag
    }
    r.skip_bits(1)?; // direct_8x8_inference_flag
    let crop = if r.read_bit()? {
        [r.read_ue()?, r.read_ue()?, r.read_ue()?, r.read_ue()?]
    } else {
        [0; 4]
    };
    let chroma_array_type = if separate_planes {
        0
    } else {
        chroma_format_idc
    };
    let (width, height) = size(
        width_mbs,
        height_units,
        frames_only,
        chroma_array_type,
        crop,
    )?;
    let vui = if r.read_bit()? {
        vui(&mut r)?
    } else {
        Vui::default()
    };
    Ok(H264Sps {
        profile_idc,
        constraint_flags,
        level_idc,
        id,
        chroma_format_idc,
        bit_depth_luma: depth_luma,
        bit_depth_chroma: depth_chroma,
        width,
        height,
        frames_only,
        sample_aspect_ratio: vui.sample_aspect_ratio,
        colour: vui.colour,
        timing: vui.timing,
    })
}

/// Steps over the scaling lists (7.3.2.1.1.1); only their presence matters here.
fn scaling_lists(r: &mut BitReader<'_>, chroma_format_idc: u32) -> Result<(), Error> {
    let lists = if chroma_format_idc == 3 { 12 } else { 8 };
    for i in 0..lists {
        if r.read_bit()? {
            let size = if i < 6 { 16 } else { 64 };
            let (mut last, mut next) = (8i64, 8i64);
            for _ in 0..size {
                if next != 0 {
                    next = (last + r.read_se()? + 256).rem_euclid(256);
                }
                if next != 0 {
                    last = next;
                }
            }
        }
    }
    Ok(())
}

/// Steps over the picture order count fields.
fn picture_order(r: &mut BitReader<'_>) -> Result<(), Error> {
    match r.read_ue()? {
        0 => {
            r.read_ue()?; // log2_max_pic_order_cnt_lsb_minus4
        }
        1 => {
            r.skip_bits(1)?; // delta_pic_order_always_zero_flag
            r.read_se()?; // offset_for_non_ref_pic
            r.read_se()?; // offset_for_top_to_bottom_field
            let cycle = r.read_ue()?;
            // The specification allows 0 to 255.
            if cycle > 255 {
                return Err(invalid("a picture order cycle longer than 255"));
            }
            for _ in 0..cycle {
                r.read_se()?;
            }
        }
        _ => {}
    }
    Ok(())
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

#[derive(Default)]
struct Vui {
    sample_aspect_ratio: Option<(u16, u16)>,
    colour: Option<Colour>,
    timing: Option<(u32, u32)>,
}

/// The VUI fields up to the timing information (annex E.1.1).
fn vui(r: &mut BitReader<'_>) -> Result<Vui, Error> {
    let (sample_aspect_ratio, colour) = vui::picture(r)?;
    let mut v = Vui {
        sample_aspect_ratio,
        colour,
        timing: None,
    };
    if r.read_bit()? {
        r.read_ue()?; // chroma_sample_loc_type_top_field
        r.read_ue()?; // chroma_sample_loc_type_bottom_field
    }
    if r.read_bit()? {
        let units = u32::try_from(r.read_bits(32)?).unwrap_or(0);
        let scale = u32::try_from(r.read_bits(32)?).unwrap_or(0);
        v.timing = Some((units, scale));
    }
    Ok(v)
}

#[cfg(test)]
mod tests;
