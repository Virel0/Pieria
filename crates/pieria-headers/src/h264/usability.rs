//! H.264's video usability information (ITU-T H.264, annex E.1.1) and its HRD parameters
//! (E.1.2).

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::{Colour, invalid, small, vui};

/// The video usability information a sequence parameter set may end with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vui {
    /// The sample aspect ratio, if given and not unspecified.
    pub sample_aspect_ratio: Option<(u16, u16)>,
    /// Colour description and range, if `video_signal_type_present_flag` is set.
    pub colour: Option<Colour>,
    /// `chroma_sample_loc_type_top_field` and `_bottom_field`, if given: 0 to 5, unchecked.
    pub chroma_sample_loc: Option<(u32, u32)>,
    /// The timing information, if given.
    pub timing: Option<Timing>,
    /// The NAL HRD parameters, if given.
    pub nal_hrd: Option<Hrd>,
    /// The VCL HRD parameters, if given.
    pub vcl_hrd: Option<Hrd>,
    /// `low_delay_hrd_flag`, false when neither HRD is given.
    pub low_delay_hrd: bool,
    /// `pic_struct_present_flag`: picture timing SEI messages carry `pic_struct`.
    pub pic_struct_present: bool,
    /// The bitstream restriction, if given.
    pub restriction: Option<BitstreamRestriction>,
}

/// The VUI's timing information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// `num_units_in_tick`.
    pub num_units_in_tick: u32,
    /// `time_scale`, in ticks per second.
    pub time_scale: u32,
    /// `fixed_frame_rate_flag`.
    pub fixed_frame_rate: bool,
}

/// Hypothetical reference decoder parameters (E.1.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hrd {
    /// `bit_rate_scale`.
    pub bit_rate_scale: u8,
    /// `cpb_size_scale`.
    pub cpb_size_scale: u8,
    /// One entry per coded picture buffer schedule, 1 to 32 (`cpb_cnt_minus1` + 1).
    pub schedules: Vec<CpbSchedule>,
    /// `initial_cpb_removal_delay_length_minus1`.
    pub initial_cpb_removal_delay_length_minus1: u8,
    /// `cpb_removal_delay_length_minus1`: with the next, sizes picture timing SEI's fields.
    pub cpb_removal_delay_length_minus1: u8,
    /// `dpb_output_delay_length_minus1`.
    pub dpb_output_delay_length_minus1: u8,
    /// `time_offset_length`.
    pub time_offset_length: u8,
}

/// One coded picture buffer schedule of an [`Hrd`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpbSchedule {
    /// `bit_rate_value_minus1`.
    pub bit_rate_value_minus1: u32,
    /// `cpb_size_value_minus1`.
    pub cpb_size_value_minus1: u32,
    /// `cbr_flag`: constant bit rate.
    pub cbr: bool,
}

/// The VUI's bitstream restriction. Its values are as the stream gives them, unchecked, as
/// encoders have been seen to get them wrong; a decoder caps them by the level's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitstreamRestriction {
    /// `motion_vectors_over_pic_boundaries_flag`.
    pub motion_vectors_over_pic_boundaries: bool,
    /// `max_bytes_per_pic_denom`.
    pub max_bytes_per_pic_denom: u32,
    /// `max_bits_per_mb_denom`.
    pub max_bits_per_mb_denom: u32,
    /// `log2_max_mv_length_horizontal`.
    pub log2_max_mv_length_horizontal: u32,
    /// `log2_max_mv_length_vertical`.
    pub log2_max_mv_length_vertical: u32,
    /// `max_num_reorder_frames`: how many frames may come before another in decoding but after
    /// it in output.
    pub max_num_reorder_frames: u32,
    /// `max_dec_frame_buffering`: the frames the decoded picture buffer needs.
    pub max_dec_frame_buffering: u32,
}

/// Reads the VUI. The part after the timing information is read only as far as it goes: a VUI
/// cut short or broken there still gives what comes before, with no HRD or restriction, as the
/// probe has always read it. Nothing after the VUI in a sequence parameter set needs its end.
pub(crate) fn read(r: &mut BitReader<'_>) -> Result<Vui, Error> {
    let (sample_aspect_ratio, colour) = vui::picture(r)?;
    let mut v = Vui {
        sample_aspect_ratio,
        colour,
        ..Vui::default()
    };
    if r.read_bit()? {
        v.chroma_sample_loc = Some((small(r.read_ue()?)?, small(r.read_ue()?)?));
    }
    if r.read_bit()? {
        v.timing = Some(Timing {
            num_units_in_tick: u32::try_from(r.read_bits(32)?).unwrap_or(0),
            time_scale: u32::try_from(r.read_bits(32)?).unwrap_or(0),
            fixed_frame_rate: r.read_bit()?,
        });
    }
    let before = v.clone();
    if rest(r, &mut v).is_err() {
        return Ok(before);
    }
    Ok(v)
}

/// The HRD parameters, picture structure flag and bitstream restriction.
fn rest(r: &mut BitReader<'_>, v: &mut Vui) -> Result<(), Error> {
    if r.read_bit()? {
        v.nal_hrd = Some(hrd(r)?);
    }
    if r.read_bit()? {
        v.vcl_hrd = Some(hrd(r)?);
    }
    if v.nal_hrd.is_some() || v.vcl_hrd.is_some() {
        v.low_delay_hrd = r.read_bit()?;
    }
    v.pic_struct_present = r.read_bit()?;
    if r.read_bit()? {
        v.restriction = Some(BitstreamRestriction {
            motion_vectors_over_pic_boundaries: r.read_bit()?,
            max_bytes_per_pic_denom: small(r.read_ue()?)?,
            max_bits_per_mb_denom: small(r.read_ue()?)?,
            log2_max_mv_length_horizontal: small(r.read_ue()?)?,
            log2_max_mv_length_vertical: small(r.read_ue()?)?,
            max_num_reorder_frames: small(r.read_ue()?)?,
            max_dec_frame_buffering: small(r.read_ue()?)?,
        });
    }
    Ok(())
}

/// HRD parameters (E.1.2).
fn hrd(r: &mut BitReader<'_>) -> Result<Hrd, Error> {
    let count = r.read_ue()?;
    if count > 31 {
        return Err(invalid("more than 32 HRD schedules"));
    }
    let field = |r: &mut BitReader<'_>, bits| {
        Ok::<u8, Error>(u8::try_from(r.read_bits(bits)?).unwrap_or(0))
    };
    let bit_rate_scale = field(r, 4)?;
    let cpb_size_scale = field(r, 4)?;
    let mut schedules = Vec::new();
    for _ in 0..=count {
        schedules.push(CpbSchedule {
            bit_rate_value_minus1: small(r.read_ue()?)?,
            cpb_size_value_minus1: small(r.read_ue()?)?,
            cbr: r.read_bit()?,
        });
    }
    Ok(Hrd {
        bit_rate_scale,
        cpb_size_scale,
        schedules,
        initial_cpb_removal_delay_length_minus1: field(r, 5)?,
        cpb_removal_delay_length_minus1: field(r, 5)?,
        dpb_output_delay_length_minus1: field(r, 5)?,
        time_offset_length: field(r, 5)?,
    })
}
