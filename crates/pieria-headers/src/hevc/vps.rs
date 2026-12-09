//! HEVC video parameter sets (ITU-T H.265, 7.3.2.1 and 7.4.3.1), which Vulkan Video takes with
//! the sequence and picture parameter sets. Their extension, for streams of more than one
//! layer, is passed over.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::hrd::{self, Hrd};
use super::ptl::{self, ProfileTierLevel};
use super::sps::{Ranges, SubLayerOrdering, ordering};
use super::unit::{NalHeader, base_layer};
use super::usability::ticks;
use crate::invalid;

/// Every field of an HEVC video parameter set but its extension, with the syntax elements'
/// names and values, as [`super::Sps`] keeps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vps {
    /// `vps_video_parameter_set_id`, 0 to 15.
    pub vps_video_parameter_set_id: u8,
    /// `vps_base_layer_internal_flag`.
    pub vps_base_layer_internal: bool,
    /// `vps_base_layer_available_flag`.
    pub vps_base_layer_available: bool,
    /// `vps_max_layers_minus1`, 0 to 62.
    pub vps_max_layers_minus1: u8,
    /// `vps_max_sub_layers_minus1`, 0 to 6.
    pub vps_max_sub_layers_minus1: u8,
    /// `vps_temporal_id_nesting_flag`.
    pub vps_temporal_id_nesting: bool,
    /// The profile, tier and level.
    pub profile_tier_level: ProfileTierLevel,
    /// `vps_sub_layer_ordering_info_present_flag`.
    pub vps_sub_layer_ordering_info_present: bool,
    /// Each sub-layer's buffering, `vps_max_sub_layers_minus1` + 1 of them.
    pub sub_layer_ordering: Vec<SubLayerOrdering>,
    /// `vps_max_layer_id`, 0 to 62.
    pub vps_max_layer_id: u8,
    /// `vps_num_layer_sets_minus1`, 0 to 1,023.
    pub vps_num_layer_sets_minus1: u16,
    /// `layer_id_included_flag[ i ][ j ]` of layer sets 1 and up, bit `j` for layer `j`.
    pub layer_id_included: Vec<u64>,
    /// The timing information and its HRDs, if `vps_timing_info_present_flag` is set.
    pub timing: Option<VpsTiming>,
    /// `vps_extension_flag`: an extension follows, for streams of more than one layer.
    pub vps_extension: bool,
}

/// A video parameter set's timing information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpsTiming {
    /// `vps_num_units_in_tick`.
    pub num_units_in_tick: u32,
    /// `vps_time_scale`.
    pub time_scale: u32,
    /// `vps_num_ticks_poc_diff_one_minus1`, if `vps_poc_proportional_to_timing_flag` is set.
    pub num_ticks_poc_diff_one_minus1: Option<u32>,
    /// The HRDs, `vps_num_hrd_parameters` of them.
    pub hrds: Vec<VpsHrd>,
}

/// One of a video parameter set's HRDs and the layer set it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpsHrd {
    /// `hrd_layer_set_idx[ i ]`.
    pub hrd_layer_set_idx: u16,
    /// `cprms_present_flag[ i ]`, inferred set for the first.
    pub cprms_present: bool,
    /// The parameters.
    pub hrd: Hrd,
}

/// The `vps_video_parameter_set_id` of the video parameter set in `nal`.
pub fn video_id(nal: &[u8]) -> Result<u8, Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::VPS, NOT_VPS)?;
    Ok(data.first().map_or(0, |b| b >> 4))
}

const NOT_VPS: &str = "a NAL unit that isn't a video parameter set";

/// Reads the video parameter set in `nal`, a whole NAL unit with its two-byte header, checking
/// each value against its range and holding its HRDs within `limits`.
pub fn parse_video(nal: &[u8], limits: &Limits) -> Result<Vps, Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::VPS, NOT_VPS)?;
    let mut r = BitReader::new(&data);
    let vps_video_parameter_set_id = bits(&mut r, 4)?;
    let vps_base_layer_internal = r.read_bit()?;
    let vps_base_layer_available = r.read_bit()?;
    let vps_max_layers_minus1 = bits(&mut r, 6)?;
    let sub_layers = bits(&mut r, 3)?;
    if vps_max_layers_minus1 > 62 || sub_layers > 6 {
        return Err(invalid("more than 63 layers or 7 sub-layers"));
    }
    let vps_temporal_id_nesting = r.read_bit()?;
    r.skip_bits(16)?; // vps_reserved_0xffff_16bits, which decoders ignore
    let profile_tier_level = ptl::read(&mut r, sub_layers)?;
    let vps_sub_layer_ordering_info_present = r.read_bit()?;
    let sub_layer_ordering = ordering(
        &mut r,
        vps_sub_layer_ordering_info_present,
        sub_layers,
        Ranges::Checked,
    )?;
    let vps_max_layer_id = bits(&mut r, 6)?;
    if vps_max_layer_id > 62 {
        return Err(invalid("a layer ID past 62"));
    }
    let sets = r.read_ue()?;
    if sets > 1023 {
        return Err(invalid("more than 1,024 layer sets"));
    }
    let mut layer_id_included = Vec::with_capacity(limits.elements(sets, 0)?);
    for _ in 0..sets {
        let mut set = 0u64;
        for j in 0..=vps_max_layer_id {
            set |= u64::from(r.read_bit()?) << j;
        }
        layer_id_included.push(set);
    }
    let vps_num_layer_sets_minus1 = u16::try_from(sets).unwrap_or(0);
    let timing = if r.read_bit()? {
        Some(timing(
            &mut r,
            vps_base_layer_internal,
            vps_num_layer_sets_minus1,
            sub_layers,
            limits,
        )?)
    } else {
        None
    };
    Ok(Vps {
        vps_video_parameter_set_id,
        vps_base_layer_internal,
        vps_base_layer_available,
        vps_max_layers_minus1,
        vps_max_sub_layers_minus1: sub_layers,
        vps_temporal_id_nesting,
        profile_tier_level,
        vps_sub_layer_ordering_info_present,
        sub_layer_ordering,
        vps_max_layer_id,
        vps_num_layer_sets_minus1,
        layer_id_included,
        timing,
        vps_extension: r.read_bit()?,
    })
}

/// The timing information and HRDs, each for a layer set from the first the base layer's
/// placement allows to the last.
fn timing(
    r: &mut BitReader<'_>,
    base_layer_internal: bool,
    layer_sets_minus1: u16,
    sub_layers: u8,
    limits: &Limits,
) -> Result<VpsTiming, Error> {
    let num_units_in_tick = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    let time_scale = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    let num_ticks_poc_diff_one_minus1 = if r.read_bit()? { Some(ticks(r)?) } else { None };
    let count = r.read_ue()?;
    if count > u64::from(layer_sets_minus1) + 1 {
        return Err(invalid("more HRDs than layer sets"));
    }
    // Each HRD holds up to 7 sub-layers of 32 schedules for each of two buffers.
    limits.elements(count.saturating_mul(7 * 64), 0)?;
    let mut hrds = Vec::new();
    for i in 0..count {
        let first = u64::from(!base_layer_internal);
        let idx = r.read_ue()?;
        if idx < first || idx > u64::from(layer_sets_minus1) {
            return Err(invalid("an HRD for a layer set that isn't there"));
        }
        let cprms_present = i == 0 || r.read_bit()?;
        hrds.push(VpsHrd {
            hrd_layer_set_idx: u16::try_from(idx).unwrap_or(0),
            cprms_present,
            hrd: hrd::read(r, cprms_present, sub_layers)?,
        });
    }
    Ok(VpsTiming {
        num_units_in_tick,
        time_scale,
        num_ticks_poc_diff_one_minus1,
        hrds,
    })
}

/// A field of `n` bits, at most 8.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    Ok(u8::try_from(r.read_bits(n)?).unwrap_or(0))
}

#[cfg(test)]
mod tests;
