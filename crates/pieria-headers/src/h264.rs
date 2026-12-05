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
    /// How many frames may come before another in decoding but after it in output: the VUI's
    /// `max_num_reorder_frames`, if its bitstream restriction gives it.
    pub max_num_reorder_frames: Option<u32>,
}

/// NAL unit types (table 7-1): an IDR picture's slice, and supplemental enhancement
/// information.
const IDR: u8 = 5;
const SEI: u8 = 6;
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
        max_num_reorder_frames: vui.max_num_reorder_frames,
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
    max_num_reorder_frames: Option<u32>,
}

/// The VUI's fields (annex E.1.1). Those after the timing are read only as far as they go: a
/// VUI cut short there still gives what comes before.
fn vui(r: &mut BitReader<'_>) -> Result<Vui, Error> {
    let (sample_aspect_ratio, colour) = vui::picture(r)?;
    let mut v = Vui {
        sample_aspect_ratio,
        colour,
        timing: None,
        max_num_reorder_frames: None,
    };
    if r.read_bit()? {
        r.read_ue()?; // chroma_sample_loc_type_top_field
        r.read_ue()?; // chroma_sample_loc_type_bottom_field
    }
    if r.read_bit()? {
        let units = u32::try_from(r.read_bits(32)?).unwrap_or(0);
        let scale = u32::try_from(r.read_bits(32)?).unwrap_or(0);
        v.timing = Some((units, scale));
        r.skip_bits(1)?; // fixed_frame_rate_flag
    }
    v.max_num_reorder_frames = reorder(r).ok().flatten();
    Ok(v)
}

/// The rest of the VUI as far as `max_num_reorder_frames`, if its bitstream restriction is
/// there: the NAL and VCL HRD parameters (annex E.1.2) are stepped over.
fn reorder(r: &mut BitReader<'_>) -> Result<Option<u32>, Error> {
    let nal_hrd = r.read_bit()?;
    if nal_hrd {
        hrd(r)?;
    }
    let vcl_hrd = r.read_bit()?;
    if vcl_hrd {
        hrd(r)?;
    }
    if nal_hrd || vcl_hrd {
        r.skip_bits(1)?; // low_delay_hrd_flag
    }
    r.skip_bits(1)?; // pic_struct_present_flag
    if !r.read_bit()? {
        return Ok(None);
    }
    r.skip_bits(1)?; // motion_vectors_over_pic_boundaries_flag
    for _ in 0..4 {
        r.read_ue()?; // byte, bit and motion vector length limits
    }
    Ok(Some(small(r.read_ue()?)?))
}

/// Steps over HRD parameters (annex E.1.2).
fn hrd(r: &mut BitReader<'_>) -> Result<(), Error> {
    let count = r.read_ue()?; // cpb_cnt_minus1, at most 31
    if count > 31 {
        return Err(invalid("more than 32 HRD schedules"));
    }
    r.skip_bits(8)?; // bit_rate_scale, cpb_size_scale
    for _ in 0..=count {
        r.read_ue()?; // bit_rate_value_minus1
        r.read_ue()?; // cpb_size_value_minus1
        r.skip_bits(1)?; // cbr_flag
    }
    r.skip_bits(20) // four lengths
}

#[cfg(test)]
mod tests;
