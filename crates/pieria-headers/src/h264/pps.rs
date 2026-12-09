//! H.264 picture parameter sets (ITU-T H.264, 7.3.2.2 and 7.4.2.2).

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::scaling::{self, ScalingLists, ScalingMatrix};
use super::sps::{Ranges, Sps, ranged};
use crate::nal::rbsp;
use crate::{invalid, small};

/// The NAL unit type of a picture parameter set.
const PPS: u8 = 8;

/// Every field of an H.264 picture parameter set, with the syntax elements' names and values,
/// as [`Sps`] keeps them. It was read under one sequence parameter set: when a new one arrives
/// with the same ID, the picture parameter sets naming it must be read again under it, as
/// [`parse_picture`] says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pps {
    /// `pic_parameter_set_id`, 0 to 255.
    pub pic_parameter_set_id: u8,
    /// `seq_parameter_set_id`, 0 to 31.
    pub seq_parameter_set_id: u8,
    /// `entropy_coding_mode_flag`: CABAC rather than CAVLC.
    pub entropy_coding_mode: bool,
    /// `bottom_field_pic_order_in_frame_present_flag`.
    pub bottom_field_pic_order_in_frame_present: bool,
    /// The slice groups, if there is more than one (`num_slice_groups_minus1` > 0): only
    /// Baseline and Extended streams use them.
    pub slice_groups: Option<SliceGroups>,
    /// `num_ref_idx_l0_default_active_minus1`, 0 to 31.
    pub num_ref_idx_l0_default_active_minus1: u8,
    /// `num_ref_idx_l1_default_active_minus1`, 0 to 31.
    pub num_ref_idx_l1_default_active_minus1: u8,
    /// `weighted_pred_flag`: P and SP slices send weights.
    pub weighted_pred: bool,
    /// `weighted_bipred_idc`: 0 default, 1 explicit (B slices send weights), 2 implicit.
    pub weighted_bipred_idc: u8,
    /// `pic_init_qp_minus26`.
    pub pic_init_qp_minus26: i8,
    /// `pic_init_qs_minus26`.
    pub pic_init_qs_minus26: i8,
    /// `chroma_qp_index_offset`, −12 to 12.
    pub chroma_qp_index_offset: i8,
    /// `deblocking_filter_control_present_flag`.
    pub deblocking_filter_control_present: bool,
    /// `constrained_intra_pred_flag`.
    pub constrained_intra_pred: bool,
    /// `redundant_pic_cnt_present_flag`.
    pub redundant_pic_cnt_present: bool,
    /// `transform_8x8_mode_flag`.
    pub transform_8x8_mode: bool,
    /// The scaling matrix, if `pic_scaling_matrix_present_flag` is set; the sequence's if not.
    pub scaling: Option<ScalingMatrix>,
    /// `second_chroma_qp_index_offset`, −12 to 12: `chroma_qp_index_offset` when not sent.
    pub second_chroma_qp_index_offset: i8,
}

/// More than one slice group, and how macroblocks map to them (`slice_group_map_type`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceGroups {
    /// `num_slice_groups_minus1`, 1 to 7.
    pub num_slice_groups_minus1: u8,
    /// The map.
    pub map: SliceGroupMap,
}

/// How macroblocks map to slice groups (7.4.2.2), by `slice_group_map_type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceGroupMap {
    /// Type 0: runs of map units, `run_length_minus1` per group, repeated.
    Interleaved(Vec<u32>),
    /// Type 1: dispersed in a fixed pattern.
    Dispersed,
    /// Type 2: rectangles, `top_left` and `bottom_right` map units per group but the last, which
    /// takes what's left.
    Foreground(Vec<(u32, u32)>),
    /// Types 3 to 5 (box-out, raster scan, wipe): a group growing by
    /// `slice_group_change_rate_minus1` + 1 map units a picture.
    Changing {
        /// `slice_group_map_type`, 3 to 5.
        map_type: u8,
        /// `slice_group_change_direction_flag`.
        change_direction: bool,
        /// `slice_group_change_rate_minus1`.
        change_rate_minus1: u32,
    },
    /// Type 6: a `slice_group_id` per map unit.
    Explicit(Vec<u8>),
}

impl Pps {
    /// The scaling lists its pictures are decoded with: its own, else its sequence's.
    pub fn scaling_lists(&self, sps: &Sps) -> ScalingLists {
        self.scaling.map_or(sps.scaling_lists(), |m| m.lists)
    }
}

/// The `pic_parameter_set_id` and `seq_parameter_set_id` of the picture parameter set in `nal`,
/// to find the sequence parameter set [`parse_picture`] needs.
pub fn picture_ids(nal: &[u8]) -> Result<(u8, u8), Error> {
    let data = payload(nal)?;
    let mut r = BitReader::new(&data);
    ids(&mut r)
}

/// Reads the picture parameter set in `nal`, a whole NAL unit with its one-byte header. Its
/// meaning depends on `sps`, the sequence parameter set it names, which must be the one given:
/// how many 8x8 scaling lists it sends (4:4:4 or not), the range of its initial QP (the bit
/// depth), the sizes of its slice group map (the picture's), and the lists its own fall back to
/// (rule B, the sequence's). So when a sequence parameter set with the same ID changes, every
/// picture parameter set naming it must be read again from its NAL unit, under the new one.
/// An explicit slice group map is held within `limits`.
pub fn parse_picture(nal: &[u8], sps: &Sps, limits: &Limits) -> Result<Pps, Error> {
    let data = payload(nal)?;
    let mut r = BitReader::new(&data);
    let (pic_parameter_set_id, seq_parameter_set_id) = ids(&mut r)?;
    if seq_parameter_set_id != sps.seq_parameter_set_id {
        return Err(invalid("a picture parameter set given another sequence's"));
    }
    let entropy_coding_mode = r.read_bit()?;
    let bottom_field_pic_order_in_frame_present = r.read_bit()?;
    let slice_groups = slice_groups(&mut r, sps, limits)?;
    let l0 = ranged(r.read_ue()?, 31, "more than 32 reference pictures")?;
    let l1 = ranged(r.read_ue()?, 31, "more than 32 reference pictures")?;
    let weighted_pred = r.read_bit()?;
    let weighted_bipred_idc = ranged(r.read_bits(2)?, 2, "a weighted prediction type of 3")?;
    let qp_offset = 6 * i64::from(sps.bit_depth_luma_minus8);
    let qp = |value: i64, low: i64, high: i64, what| {
        (low..=high)
            .contains(&value)
            .then(|| i8::try_from(value).ok())
            .flatten()
            .ok_or(invalid(what))
    };
    let pic_init_qp_minus26 = qp(
        r.read_se()?,
        -26 - qp_offset,
        25,
        "an initial QP out of range",
    )?;
    let pic_init_qs_minus26 = qp(r.read_se()?, -26, 25, "an initial QS out of range")?;
    let chroma_qp_index_offset = qp(r.read_se()?, -12, 12, "a chroma QP offset past 12")?;
    let mut p = Pps {
        pic_parameter_set_id,
        seq_parameter_set_id,
        entropy_coding_mode,
        bottom_field_pic_order_in_frame_present,
        slice_groups,
        num_ref_idx_l0_default_active_minus1: l0,
        num_ref_idx_l1_default_active_minus1: l1,
        weighted_pred,
        weighted_bipred_idc,
        pic_init_qp_minus26,
        pic_init_qs_minus26,
        chroma_qp_index_offset,
        deblocking_filter_control_present: r.read_bit()?,
        constrained_intra_pred: r.read_bit()?,
        redundant_pic_cnt_present: r.read_bit()?,
        transform_8x8_mode: false,
        scaling: None,
        second_chroma_qp_index_offset: chroma_qp_index_offset,
    };
    if more_rbsp_data(&r, &data) {
        p.transform_8x8_mode = r.read_bit()?;
        if r.read_bit()? {
            let chroma_8x8 = if sps.chroma_format_idc == 3 { 6 } else { 2 };
            let count = 6 + if p.transform_8x8_mode { chroma_8x8 } else { 0 };
            // Fall-back rule B, from the sequence's lists, when it sends a matrix; else rule A.
            let lists = sps.scaling.as_ref().map(|m| &m.lists);
            p.scaling = Some(scaling::read(&mut r, count, lists, Ranges::Checked)?);
        }
        p.second_chroma_qp_index_offset = qp(r.read_se()?, -12, 12, "a chroma QP offset past 12")?;
    }
    Ok(p)
}

/// The RBSP of the picture parameter set in `nal`.
fn payload(nal: &[u8]) -> Result<Vec<u8>, Error> {
    let (&header, payload) = nal.split_first().ok_or(Error::Truncated { at: 0 })?;
    if header & 0x1F != PPS {
        return Err(invalid("a NAL unit that isn't a picture parameter set"));
    }
    Ok(rbsp(payload))
}

fn ids(r: &mut BitReader<'_>) -> Result<(u8, u8), Error> {
    let pps = ranged(r.read_ue()?, 255, "a picture parameter set ID past 255")?;
    let sps = ranged(r.read_ue()?, 31, "a parameter set ID past 31")?;
    Ok((pps, sps))
}

/// Whether anything but the RBSP's trailing bits is left (7.2): its last 1 bit is the stop bit.
fn more_rbsp_data(r: &BitReader<'_>, data: &[u8]) -> bool {
    let Some((index, &last)) = data.iter().enumerate().rev().find(|(_, b)| **b != 0) else {
        return false;
    };
    let stop = u64::try_from(index).unwrap_or(u64::MAX) * 8 + 7 - u64::from(last.trailing_zeros());
    r.position() < stop
}

/// The slice group fields, if `num_slice_groups_minus1` isn't 0.
fn slice_groups(
    r: &mut BitReader<'_>,
    sps: &Sps,
    limits: &Limits,
) -> Result<Option<SliceGroups>, Error> {
    let groups = ranged(r.read_ue()?, 7, "more than 8 slice groups")?;
    if groups == 0 {
        return Ok(None);
    }
    let units = sps.pic_size_in_map_units();
    let unit = |r: &mut BitReader<'_>| {
        let value = small(r.read_ue()?)?;
        (value < units)
            .then_some(value)
            .ok_or(invalid("a slice group past the picture"))
    };
    let map = match r.read_ue()? {
        0 => {
            let runs = (0..=groups).map(|_| unit(r)).collect::<Result<_, _>>()?;
            SliceGroupMap::Interleaved(runs)
        }
        1 => SliceGroupMap::Dispersed,
        2 => {
            let width = sps.width_in_mbs();
            let mut corners = Vec::new();
            for _ in 0..groups {
                let (top_left, bottom_right) = (unit(r)?, unit(r)?);
                if top_left > bottom_right || top_left % width > bottom_right % width {
                    return Err(invalid("a slice group rectangle upside down"));
                }
                corners.push((top_left, bottom_right));
            }
            SliceGroupMap::Foreground(corners)
        }
        map_type @ 3..=5 => SliceGroupMap::Changing {
            map_type: u8::try_from(map_type).unwrap_or(3),
            change_direction: r.read_bit()?,
            change_rate_minus1: unit(r)?,
        },
        6 => SliceGroupMap::Explicit(explicit(r, groups, units, limits)?),
        _ => return Err(invalid("a slice group map type past 6")),
    };
    Ok(Some(SliceGroups {
        num_slice_groups_minus1: groups,
        map,
    }))
}

/// Type 6's `slice_group_id` per map unit, each Ceil(Log2(`groups` + 1)) bits.
fn explicit(
    r: &mut BitReader<'_>,
    groups: u8,
    units: u32,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let count = r.read_ue()?.saturating_add(1);
    if count != u64::from(units) {
        return Err(invalid(
            "a slice group map of another size than the picture",
        ));
    }
    let bits = u32::BITS - u32::from(groups).leading_zeros();
    if count.saturating_mul(u64::from(bits)) > r.bits_left() {
        return Err(Error::Truncated {
            at: r.position() / 8,
        });
    }
    let mut ids = Vec::with_capacity(limits.elements(count, r.position() / 8)?);
    for _ in 0..count {
        let id = u8::try_from(r.read_bits(bits)?).unwrap_or(u8::MAX);
        if id > groups {
            return Err(invalid("a slice group ID past the last group"));
        }
        ids.push(id);
    }
    Ok(ids)
}

#[cfg(test)]
mod tests;
