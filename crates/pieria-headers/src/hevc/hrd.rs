//! HEVC's hypothetical reference decoder parameters (ITU-T H.265, annex E.2.2, E.2.3 and E.3.2),
//! as video parameter sets and VUIs carry them.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::{invalid, small};

/// `hrd_parameters( commonInfPresentFlag, maxNumSubLayersMinus1 )`. The fields shared by every
/// sub-layer hold 0 (and the flags false) when `commonInfPresentFlag` is 0.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hrd {
    /// `nal_hrd_parameters_present_flag`.
    pub nal_hrd_parameters_present: bool,
    /// `vcl_hrd_parameters_present_flag`.
    pub vcl_hrd_parameters_present: bool,
    /// `sub_pic_hrd_params_present_flag`.
    pub sub_pic_hrd_params_present: bool,
    /// `tick_divisor_minus2`.
    pub tick_divisor_minus2: u8,
    /// `du_cpb_removal_delay_increment_length_minus1`.
    pub du_cpb_removal_delay_increment_length_minus1: u8,
    /// `sub_pic_cpb_params_in_pic_timing_sei_flag`.
    pub sub_pic_cpb_params_in_pic_timing_sei: bool,
    /// `dpb_output_delay_du_length_minus1`.
    pub dpb_output_delay_du_length_minus1: u8,
    /// `bit_rate_scale`.
    pub bit_rate_scale: u8,
    /// `cpb_size_scale`.
    pub cpb_size_scale: u8,
    /// `cpb_size_du_scale`.
    pub cpb_size_du_scale: u8,
    /// `initial_cpb_removal_delay_length_minus1`.
    pub initial_cpb_removal_delay_length_minus1: u8,
    /// `au_cpb_removal_delay_length_minus1`.
    pub au_cpb_removal_delay_length_minus1: u8,
    /// `dpb_output_delay_length_minus1`.
    pub dpb_output_delay_length_minus1: u8,
    /// One entry per sub-layer, `maxNumSubLayersMinus1` + 1 of them.
    pub sub_layers: Vec<HrdSubLayer>,
}

/// One sub-layer's part of an [`Hrd`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HrdSubLayer {
    /// `fixed_pic_rate_general_flag`.
    pub fixed_pic_rate_general: bool,
    /// `fixed_pic_rate_within_cvs_flag`, inferred set when the general flag is.
    pub fixed_pic_rate_within_cvs: bool,
    /// `elemental_duration_in_tc_minus1`, 0 to 2,047.
    pub elemental_duration_in_tc_minus1: u16,
    /// `low_delay_hrd_flag`.
    pub low_delay_hrd: bool,
    /// `cpb_cnt_minus1`, 0 to 31.
    pub cpb_cnt_minus1: u8,
    /// The NAL HRD's schedules, `cpb_cnt_minus1` + 1 of them if it is present.
    pub nal: Vec<CpbSchedule>,
    /// The VCL HRD's schedules, likewise.
    pub vcl: Vec<CpbSchedule>,
}

/// One coded picture buffer schedule (`sub_layer_hrd_parameters`, E.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpbSchedule {
    /// `bit_rate_value_minus1`.
    pub bit_rate_value_minus1: u32,
    /// `cpb_size_value_minus1`.
    pub cpb_size_value_minus1: u32,
    /// `cpb_size_du_value_minus1`, with sub-picture parameters.
    pub cpb_size_du_value_minus1: u32,
    /// `bit_rate_du_value_minus1`, with sub-picture parameters.
    pub bit_rate_du_value_minus1: u32,
    /// `cbr_flag`: constant bit rate.
    pub cbr: bool,
}

/// Reads `hrd_parameters( common, max_sub_layers_minus1 )`; `max_sub_layers_minus1` is at most
/// 7, as a 3-bit field gives it.
pub(crate) fn read(
    r: &mut BitReader<'_>,
    common: bool,
    max_sub_layers_minus1: u8,
) -> Result<Hrd, Error> {
    let mut h = Hrd::default();
    if common {
        h.nal_hrd_parameters_present = r.read_bit()?;
        h.vcl_hrd_parameters_present = r.read_bit()?;
        if h.nal_hrd_parameters_present || h.vcl_hrd_parameters_present {
            h.sub_pic_hrd_params_present = r.read_bit()?;
            if h.sub_pic_hrd_params_present {
                h.tick_divisor_minus2 = bits(r, 8)?;
                h.du_cpb_removal_delay_increment_length_minus1 = bits(r, 5)?;
                h.sub_pic_cpb_params_in_pic_timing_sei = r.read_bit()?;
                h.dpb_output_delay_du_length_minus1 = bits(r, 5)?;
            }
            h.bit_rate_scale = bits(r, 4)?;
            h.cpb_size_scale = bits(r, 4)?;
            if h.sub_pic_hrd_params_present {
                h.cpb_size_du_scale = bits(r, 4)?;
            }
            h.initial_cpb_removal_delay_length_minus1 = bits(r, 5)?;
            h.au_cpb_removal_delay_length_minus1 = bits(r, 5)?;
            h.dpb_output_delay_length_minus1 = bits(r, 5)?;
        }
    }
    for _ in 0..=max_sub_layers_minus1.min(7) {
        let sub_layer = sub_layer(r, &h)?;
        h.sub_layers.push(sub_layer);
    }
    Ok(h)
}

/// One sub-layer's fields of the loop in E.2.2.
fn sub_layer(r: &mut BitReader<'_>, h: &Hrd) -> Result<HrdSubLayer, Error> {
    let mut s = HrdSubLayer {
        fixed_pic_rate_general: r.read_bit()?,
        ..HrdSubLayer::default()
    };
    s.fixed_pic_rate_within_cvs = s.fixed_pic_rate_general || r.read_bit()?;
    if s.fixed_pic_rate_within_cvs {
        let duration = r.read_ue()?;
        if duration > 2047 {
            return Err(invalid("an elemental duration past 2,048 clock ticks"));
        }
        s.elemental_duration_in_tc_minus1 = u16::try_from(duration).unwrap_or(0);
    } else {
        s.low_delay_hrd = r.read_bit()?;
    }
    if !s.low_delay_hrd {
        let count = r.read_ue()?;
        if count > 31 {
            return Err(invalid("more than 32 coded picture buffer schedules"));
        }
        s.cpb_cnt_minus1 = u8::try_from(count).unwrap_or(0);
    }
    let schedules = usize::from(s.cpb_cnt_minus1) + 1;
    if h.nal_hrd_parameters_present {
        s.nal = schedules_of(r, schedules, h.sub_pic_hrd_params_present)?;
    }
    if h.vcl_hrd_parameters_present {
        s.vcl = schedules_of(r, schedules, h.sub_pic_hrd_params_present)?;
    }
    Ok(s)
}

/// `sub_layer_hrd_parameters( )`: `count` schedules, at most 32.
fn schedules_of(
    r: &mut BitReader<'_>,
    count: usize,
    sub_pic: bool,
) -> Result<Vec<CpbSchedule>, Error> {
    let mut out = Vec::with_capacity(count.min(32));
    for _ in 0..count.min(32) {
        let mut s = CpbSchedule {
            bit_rate_value_minus1: value(r)?,
            cpb_size_value_minus1: value(r)?,
            ..CpbSchedule::default()
        };
        if sub_pic {
            s.cpb_size_du_value_minus1 = value(r)?;
            s.bit_rate_du_value_minus1 = value(r)?;
        }
        s.cbr = r.read_bit()?;
        out.push(s);
    }
    Ok(out)
}

/// A schedule's value, 0 to 2^32 − 2.
fn value(r: &mut BitReader<'_>) -> Result<u32, Error> {
    let v = small(r.read_ue()?)?;
    if v == u32::MAX {
        return Err(invalid("a bit rate or buffer size past 2^32"));
    }
    Ok(v)
}

/// A field of `n` bits, at most 8.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    Ok(u8::try_from(r.read_bits(n)?).unwrap_or(0))
}
