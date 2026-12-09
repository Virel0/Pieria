//! HEVC picture parameter sets (ITU-T H.265, 7.3.2.3 and 7.4.3.3).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::scaling::{self, ScalingLists};
use super::sps::{Ranges, Sps};
use super::unit::{NalHeader, base_layer};
use crate::invalid;

mod parts;

pub use parts::{ChromaQpOffsetList, Deblocking, PpsRangeExtension, Tiles};
pub(crate) use parts::{chroma_offset, deblocking_offset};

/// Every field of an HEVC picture parameter set, with the syntax elements' names and values,
/// as [`Sps`] keeps them. It was read under one sequence parameter set: when a new one arrives
/// with the same ID, the picture parameter sets naming it must be read again under it, as
/// [`parse_picture`] says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pps {
    /// `pps_pic_parameter_set_id`, 0 to 63.
    pub pps_pic_parameter_set_id: u8,
    /// `pps_seq_parameter_set_id`, 0 to 15.
    pub pps_seq_parameter_set_id: u8,
    /// `dependent_slice_segments_enabled_flag`.
    pub dependent_slice_segments_enabled: bool,
    /// `output_flag_present_flag`: slice headers carry `pic_output_flag`.
    pub output_flag_present: bool,
    /// `num_extra_slice_header_bits`, 0 to 7 (decoders take any, 7.4.3.3.1).
    pub num_extra_slice_header_bits: u8,
    /// `sign_data_hiding_enabled_flag`.
    pub sign_data_hiding_enabled: bool,
    /// `cabac_init_present_flag`.
    pub cabac_init_present: bool,
    /// `num_ref_idx_l0_default_active_minus1`, 0 to 14.
    pub num_ref_idx_l0_default_active_minus1: u8,
    /// `num_ref_idx_l1_default_active_minus1`, 0 to 14.
    pub num_ref_idx_l1_default_active_minus1: u8,
    /// `init_qp_minus26`, −(26 + `QpBdOffsetY`) to 25.
    pub init_qp_minus26: i8,
    /// `constrained_intra_pred_flag`.
    pub constrained_intra_pred: bool,
    /// `transform_skip_enabled_flag`.
    pub transform_skip_enabled: bool,
    /// `cu_qp_delta_enabled_flag`.
    pub cu_qp_delta_enabled: bool,
    /// `diff_cu_qp_delta_depth`, 0 when not sent.
    pub diff_cu_qp_delta_depth: u8,
    /// `pps_cb_qp_offset`, −12 to 12.
    pub pps_cb_qp_offset: i8,
    /// `pps_cr_qp_offset`, −12 to 12.
    pub pps_cr_qp_offset: i8,
    /// `pps_slice_chroma_qp_offsets_present_flag`.
    pub pps_slice_chroma_qp_offsets_present: bool,
    /// `weighted_pred_flag`: P slices send weights.
    pub weighted_pred: bool,
    /// `weighted_bipred_flag`: B slices send weights.
    pub weighted_bipred: bool,
    /// `transquant_bypass_enabled_flag`.
    pub transquant_bypass_enabled: bool,
    /// The tiles, if `tiles_enabled_flag` is set.
    pub tiles: Option<Tiles>,
    /// `entropy_coding_sync_enabled_flag`: wavefront parallel processing.
    pub entropy_coding_sync_enabled: bool,
    /// `pps_loop_filter_across_slices_enabled_flag`.
    pub pps_loop_filter_across_slices_enabled: bool,
    /// The deblocking control, if `deblocking_filter_control_present_flag` is set.
    pub deblocking: Option<Deblocking>,
    /// The scaling lists, if `pps_scaling_list_data_present_flag` is set.
    pub scaling_list_data: Option<ScalingLists>,
    /// `lists_modification_present_flag`.
    pub lists_modification_present: bool,
    /// `log2_parallel_merge_level_minus2`.
    pub log2_parallel_merge_level_minus2: u8,
    /// `slice_segment_header_extension_present_flag`.
    pub slice_segment_header_extension_present: bool,
    /// The range extension, if `pps_range_extension_flag` is set.
    pub range_extension: Option<PpsRangeExtension>,
}

impl Pps {
    /// The scaling lists its pictures use: its own, else the sequence's (None when scaling
    /// lists are off).
    pub fn scaling_lists(&self, sps: &Sps) -> Option<ScalingLists> {
        self.scaling_list_data.or_else(|| sps.scaling_lists())
    }

    /// `pps_deblocking_filter_disabled_flag`.
    pub fn deblocking_filter_disabled(&self) -> bool {
        self.deblocking
            .is_some_and(|d| d.pps_deblocking_filter_disabled)
    }
}

const NOT_PPS: &str = "a NAL unit that isn't a picture parameter set";

/// The `pps_pic_parameter_set_id` and `pps_seq_parameter_set_id` of the picture parameter set
/// in `nal`, to find the sequence parameter set [`parse_picture`] needs.
pub fn picture_ids(nal: &[u8]) -> Result<(u8, u8), Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::PPS, NOT_PPS)?;
    ids(&mut BitReader::new(&data))
}

fn ids(r: &mut BitReader<'_>) -> Result<(u8, u8), Error> {
    let pps = Ranges::Checked.small(r.read_ue()?, 63, "a picture parameter set ID past 63")?;
    let sps = Ranges::Checked.small(r.read_ue()?, 15, "a sequence parameter set ID past 15")?;
    Ok((pps, sps))
}

/// Reads the picture parameter set in `nal`, a whole NAL unit with its two-byte header, of the
/// base layer. `sps` is the sequence parameter set it names, which sizes its tiles and bounds
/// its values. Refused besides: more than 20 tile columns or 22 tile rows (the most any level
/// allows, table A.8, and the most Vulkan Video holds), and the multilayer, 3D and screen
/// content coding extensions.
pub fn parse_picture(nal: &[u8], sps: &Sps) -> Result<Pps, Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::PPS, NOT_PPS)?;
    let mut r = BitReader::new(&data);
    let (pps_pic_parameter_set_id, pps_seq_parameter_set_id) = ids(&mut r)?;
    if pps_seq_parameter_set_id != sps.sps_seq_parameter_set_id {
        return Err(invalid("a picture parameter set given another sequence's"));
    }
    let mut p = first_part(
        &mut r,
        sps,
        pps_pic_parameter_set_id,
        pps_seq_parameter_set_id,
    )?;
    p.weighted_pred = r.read_bit()?;
    p.weighted_bipred = r.read_bit()?;
    p.transquant_bypass_enabled = r.read_bit()?;
    let tiles_enabled = r.read_bit()?;
    p.entropy_coding_sync_enabled = r.read_bit()?;
    if tiles_enabled {
        p.tiles = Some(parts::tiles(&mut r, sps)?);
    }
    p.pps_loop_filter_across_slices_enabled = r.read_bit()?;
    if r.read_bit()? {
        p.deblocking = Some(parts::deblocking(&mut r)?);
    }
    if r.read_bit()? {
        if !sps.scaling_list_enabled {
            return Err(invalid("scaling lists sent with scaling lists off"));
        }
        p.scaling_list_data = Some(scaling::read(&mut r)?);
    }
    p.lists_modification_present = r.read_bit()?;
    let ctb = u8::try_from(sps.ctb_log2_size().saturating_sub(2)).unwrap_or(0);
    let merge = r.read_ue()?;
    p.log2_parallel_merge_level_minus2 =
        Ranges::Checked.small(merge, ctb, "a merge level past the block")?;
    p.slice_segment_header_extension_present = r.read_bit()?;
    if r.read_bit()? {
        let range = r.read_bit()?;
        if r.read_bit()? || r.read_bit()? || r.read_bit()? {
            return Err(invalid(
                "a multilayer, 3D or screen content coding picture parameter set",
            ));
        }
        r.skip_bits(4)?; // pps_extension_4bits: any data they flag is to be ignored
        if range {
            p.range_extension = Some(parts::range_extension(&mut r, sps, &p)?);
        }
    }
    Ok(p)
}

/// From `dependent_slice_segments_enabled_flag` to `pps_slice_chroma_qp_offsets_present_flag`.
fn first_part(r: &mut BitReader<'_>, sps: &Sps, id: u8, sps_id: u8) -> Result<Pps, Error> {
    let checked = Ranges::Checked;
    let dependent_slice_segments_enabled = r.read_bit()?;
    let output_flag_present = r.read_bit()?;
    let num_extra_slice_header_bits = u8::try_from(r.read_bits(3)?).unwrap_or(0);
    let sign_data_hiding_enabled = r.read_bit()?;
    let cabac_init_present = r.read_bit()?;
    let l0 = checked.small(r.read_ue()?, 14, REFS)?;
    let l1 = checked.small(r.read_ue()?, 14, REFS)?;
    let qp_bd_offset = 6 * i64::from(sps.bit_depth_luma_minus8);
    let init_qp_minus26 =
        parts::signed(r.read_se()?, -(26 + qp_bd_offset), 25, "a QP out of range")?;
    let constrained_intra_pred = r.read_bit()?;
    let transform_skip_enabled = r.read_bit()?;
    let cu_qp_delta_enabled = r.read_bit()?;
    let mut diff_cu_qp_delta_depth = 0;
    if cu_qp_delta_enabled {
        let max = sps.log2_diff_max_min_luma_coding_block_size;
        diff_cu_qp_delta_depth = checked.small(r.read_ue()?, max, "a QP depth past the block")?;
    }
    let pps_cb_qp_offset = parts::chroma_offset(r.read_se()?)?;
    let pps_cr_qp_offset = parts::chroma_offset(r.read_se()?)?;
    Ok(Pps {
        pps_pic_parameter_set_id: id,
        pps_seq_parameter_set_id: sps_id,
        dependent_slice_segments_enabled,
        output_flag_present,
        num_extra_slice_header_bits,
        sign_data_hiding_enabled,
        cabac_init_present,
        num_ref_idx_l0_default_active_minus1: l0,
        num_ref_idx_l1_default_active_minus1: l1,
        init_qp_minus26,
        constrained_intra_pred,
        transform_skip_enabled,
        cu_qp_delta_enabled,
        diff_cu_qp_delta_depth,
        pps_cb_qp_offset,
        pps_cr_qp_offset,
        pps_slice_chroma_qp_offsets_present: r.read_bit()?,
        weighted_pred: false,
        weighted_bipred: false,
        transquant_bypass_enabled: false,
        tiles: None,
        entropy_coding_sync_enabled: false,
        pps_loop_filter_across_slices_enabled: false,
        deblocking: None,
        scaling_list_data: None,
        lists_modification_present: false,
        log2_parallel_merge_level_minus2: 0,
        slice_segment_header_extension_present: false,
        range_extension: None,
    })
}

const REFS: &str = "more than 15 active references";

#[cfg(test)]
mod tests;
