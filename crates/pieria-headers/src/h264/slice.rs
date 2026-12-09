//! H.264 slice headers (ITU-T H.264, 7.3.3 and 7.4.3), up to where the slice data starts.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::pps::{Pps, SliceGroupMap};
use super::sps::{PicOrderCntType, Sps, ranged};
use crate::nal::rbsp;
use crate::{invalid, small};

mod parts;

pub use parts::{ListModification, Mmco, PredWeight, PredWeightTable, RefPicMarking};

/// NAL unit types (table 7-1): a slice of a picture that isn't IDR, and of one that is.
const NON_IDR: u8 = 1;
const IDR: u8 = 5;

/// What a slice is coded as, `slice_type` modulo 5 (table 7-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceKind {
    /// Predicted from one list.
    P,
    /// Predicted from two lists.
    B,
    /// Intra only.
    I,
    /// Switching P (Extended profile).
    Sp,
    /// Switching I (Extended profile).
    Si,
}

/// Every field of an H.264 slice header, with the syntax elements' names and values, as
/// [`super::Sps`] keeps them. Fields a slice doesn't send hold what 7.4.3 infers for them, or
/// 0 where it infers nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
    /// `nal_ref_idc` of its NAL unit: 0 when the picture isn't a reference.
    pub nal_ref_idc: u8,
    /// Whether its NAL unit type is 5, a slice of an IDR picture.
    pub idr: bool,
    /// `first_mb_in_slice`.
    pub first_mb_in_slice: u32,
    /// `slice_type`, 0 to 9: 5 and above say every slice of the picture has this type.
    pub slice_type: u8,
    /// `pic_parameter_set_id`.
    pub pic_parameter_set_id: u8,
    /// `colour_plane_id`, 0 to 2, when colour planes are coded apart.
    pub colour_plane_id: u8,
    /// `frame_num`.
    pub frame_num: u32,
    /// `field_pic_flag`: the picture is a field.
    pub field_pic: bool,
    /// `bottom_field_flag`: that field is the bottom one.
    pub bottom_field: bool,
    /// `idr_pic_id`, in IDR pictures.
    pub idr_pic_id: u16,
    /// `pic_order_cnt_lsb`, with picture order count type 0.
    pub pic_order_cnt_lsb: u32,
    /// `delta_pic_order_cnt_bottom`, with type 0.
    pub delta_pic_order_cnt_bottom: i32,
    /// `delta_pic_order_cnt[0]` and `[1]`, with type 1.
    pub delta_pic_order_cnt: [i32; 2],
    /// `redundant_pic_cnt`, 0 to 127.
    pub redundant_pic_cnt: u8,
    /// `direct_spatial_mv_pred_flag`, in B slices.
    pub direct_spatial_mv_pred: bool,
    /// `num_ref_idx_active_override_flag`.
    pub num_ref_idx_active_override: bool,
    /// `num_ref_idx_l0_active_minus1`, sent or the picture parameter set's default: up to 15
    /// in frames and 31 in fields; 0 in I and SI slices.
    pub num_ref_idx_l0_active_minus1: u8,
    /// `num_ref_idx_l1_active_minus1`, likewise; 0 but in B slices.
    pub num_ref_idx_l1_active_minus1: u8,
    /// `ref_pic_list_modification_flag_l0`.
    pub ref_pic_list_modification_l0: bool,
    /// List 0's modifications.
    pub modifications_l0: Vec<ListModification>,
    /// `ref_pic_list_modification_flag_l1`.
    pub ref_pic_list_modification_l1: bool,
    /// List 1's modifications.
    pub modifications_l1: Vec<ListModification>,
    /// The prediction weight table, if the slice sends one.
    pub pred_weight_table: Option<PredWeightTable>,
    /// Decoded reference picture marking, in reference pictures' slices.
    pub dec_ref_pic_marking: Option<RefPicMarking>,
    /// `cabac_init_idc`, 0 to 2.
    pub cabac_init_idc: u8,
    /// `slice_qp_delta`.
    pub slice_qp_delta: i8,
    /// `sp_for_switch_flag`, in SP slices.
    pub sp_for_switch: bool,
    /// `slice_qs_delta`, in SP and SI slices.
    pub slice_qs_delta: i8,
    /// `disable_deblocking_filter_idc`, 0 to 2.
    pub disable_deblocking_filter_idc: u8,
    /// `slice_alpha_c0_offset_div2`, −6 to 6.
    pub slice_alpha_c0_offset_div2: i8,
    /// `slice_beta_offset_div2`, −6 to 6.
    pub slice_beta_offset_div2: i8,
    /// `slice_group_change_cycle`, with slice group map types 3 to 5.
    pub slice_group_change_cycle: u32,
    /// Where `slice_data()` starts, in bits from the start of the NAL unit's header with the
    /// emulation prevention bytes taken out: the end of the header. With CABAC, the alignment
    /// bits come first in the slice data.
    pub header_bits: u64,
    /// The same place in bits from the start of the NAL unit as given, emulation prevention
    /// bytes and all, as VA-API's `slice_data_bit_offset` counts it.
    pub data_bit_offset: u64,
}

impl SliceHeader {
    /// What the slice is coded as.
    pub fn kind(&self) -> SliceKind {
        kind(self.slice_type)
    }

    /// Whether it holds memory management control operation 5, which resets frame numbers and
    /// picture order counts.
    pub fn resets_counts(&self) -> bool {
        matches!(&self.dec_ref_pic_marking, Some(RefPicMarking::Adaptive(ops)) if ops.contains(&Mmco::UnmarkAll))
    }
}

fn kind(slice_type: u8) -> SliceKind {
    match slice_type % 5 {
        0 => SliceKind::P,
        1 => SliceKind::B,
        2 => SliceKind::I,
        3 => SliceKind::Sp,
        _ => SliceKind::Si,
    }
}

/// The `pic_parameter_set_id` of the slice in `nal`, to find the parameter sets
/// [`parse_slice_header`] needs. Only NAL unit types 1 and 5 are slices it reads.
pub fn slice_pps_id(nal: &[u8]) -> Result<u8, Error> {
    let (_, data) = unit(nal)?;
    let mut r = BitReader::new(&data);
    r.read_ue()?; // first_mb_in_slice
    ranged(r.read_ue()?, 9, "a slice type past 9")?;
    ranged(r.read_ue()?, 255, "a picture parameter set ID past 255")
}

/// Reads the header of the slice in `nal`, a whole NAL unit with its one-byte header, of type 1
/// or 5. `pps` is the picture parameter set it names and `sps` the sequence parameter set that
/// one names. Memory management operations are held within `limits`.
pub fn parse_slice_header(
    nal: &[u8],
    sps: &Sps,
    pps: &Pps,
    limits: &Limits,
) -> Result<SliceHeader, Error> {
    let (header, data) = unit(nal)?;
    let mut r = BitReader::new(&data);
    let mut s = first_part(&mut r, header, sps, pps)?;
    lists_and_weights(&mut r, &mut s, sps, pps)?;
    if s.nal_ref_idc != 0 {
        s.dec_ref_pic_marking = Some(parts::marking(&mut r, s.idr, limits)?);
    }
    let kind = s.kind();
    if pps.entropy_coding_mode && !matches!(kind, SliceKind::I | SliceKind::Si) {
        s.cabac_init_idc = ranged(r.read_ue()?, 2, "a CABAC initialisation type past 2")?;
    }
    let qp_offset = 6 * i64::from(sps.bit_depth_luma_minus8);
    let qp = 26 + i64::from(pps.pic_init_qp_minus26);
    s.slice_qp_delta = delta_within(r.read_se()?, qp, -qp_offset, "a slice QP out of range")?;
    if matches!(kind, SliceKind::Sp | SliceKind::Si) {
        s.sp_for_switch = kind == SliceKind::Sp && r.read_bit()?;
        let qs = 26 + i64::from(pps.pic_init_qs_minus26);
        s.slice_qs_delta = delta_within(r.read_se()?, qs, 0, "a slice QS out of range")?;
    }
    if pps.deblocking_filter_control_present {
        s.disable_deblocking_filter_idc = ranged(r.read_ue()?, 2, "a deblocking mode past 2")?;
        if s.disable_deblocking_filter_idc != 1 {
            s.slice_alpha_c0_offset_div2 = deblocking_offset(&mut r)?;
            s.slice_beta_offset_div2 = deblocking_offset(&mut r)?;
        }
    }
    if let Some(SliceGroupMap::Changing {
        change_rate_minus1, ..
    }) = pps.slice_groups.as_ref().map(|g| &g.map)
    {
        s.slice_group_change_cycle = change_cycle(&mut r, sps, *change_rate_minus1)?;
    }
    s.header_bits = 8 + r.position();
    s.data_bit_offset = 8 + escaped_bits(nal.get(1..).unwrap_or(&[]), r.position());
    Ok(s)
}

/// A slice NAL unit's header byte and RBSP.
fn unit(nal: &[u8]) -> Result<(u8, Vec<u8>), Error> {
    let (&header, payload) = nal.split_first().ok_or(Error::Truncated { at: 0 })?;
    if ![NON_IDR, IDR].contains(&(header & 0x1F)) {
        return Err(invalid("a NAL unit that isn't a slice of type 1 or 5"));
    }
    Ok((header, rbsp(payload)))
}

/// The header from `first_mb_in_slice` to `redundant_pic_cnt`.
fn first_part(
    r: &mut BitReader<'_>,
    header: u8,
    sps: &Sps,
    pps: &Pps,
) -> Result<SliceHeader, Error> {
    let nal_ref_idc = (header >> 5) & 3;
    let idr = header & 0x1F == IDR;
    let first_mb_in_slice = small(r.read_ue()?)?;
    let slice_type = ranged(r.read_ue()?, 9, "a slice type past 9")?;
    if idr && (nal_ref_idc == 0 || !matches!(kind(slice_type), SliceKind::I | SliceKind::Si)) {
        return Err(invalid("an IDR slice that isn't an intra reference"));
    }
    let pic_parameter_set_id = ranged(r.read_ue()?, 255, "a picture parameter set ID past 255")?;
    if pic_parameter_set_id != pps.pic_parameter_set_id
        || pps.seq_parameter_set_id != sps.seq_parameter_set_id
    {
        return Err(invalid("a slice given other parameter sets than it names"));
    }
    let mut s = blank(
        nal_ref_idc,
        idr,
        first_mb_in_slice,
        slice_type,
        pic_parameter_set_id,
    );
    if sps.separate_colour_plane {
        s.colour_plane_id = ranged(r.read_bits(2)?, 2, "a colour plane past 2")?;
    }
    let frame_num_bits = u32::from(sps.log2_max_frame_num_minus4) + 4;
    s.frame_num = u32::try_from(r.read_bits(frame_num_bits)?).unwrap_or(0);
    if idr && s.frame_num != 0 {
        return Err(invalid("an IDR picture with a frame number"));
    }
    if !sps.frame_mbs_only {
        s.field_pic = r.read_bit()?;
        if s.field_pic {
            s.bottom_field = r.read_bit()?;
        }
    }
    let mbaff = sps.mb_adaptive_frame_field && !s.field_pic;
    let macroblocks = sps.width_in_mbs().saturating_mul(sps.frame_height_in_mbs());
    let in_picture = macroblocks >> u32::from(s.field_pic);
    if u64::from(first_mb_in_slice) << u32::from(mbaff) >= u64::from(in_picture) {
        return Err(invalid("a slice starting past its picture"));
    }
    if idr {
        s.idr_pic_id = u16::try_from(r.read_ue()?).map_err(|_| invalid("an IDR ID past 65535"))?;
    }
    pic_order_fields(r, &mut s, sps, pps)?;
    if pps.redundant_pic_cnt_present {
        s.redundant_pic_cnt = ranged(r.read_ue()?, 127, "a redundant picture count past 127")?;
    }
    Ok(s)
}

/// The picture order count fields its type sends.
fn pic_order_fields(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    pps: &Pps,
) -> Result<(), Error> {
    let bottom_too = pps.bottom_field_pic_order_in_frame_present && !s.field_pic;
    match &sps.pic_order_cnt {
        PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4: bits,
        } => {
            let bits = u32::from(*bits) + 4;
            s.pic_order_cnt_lsb = u32::try_from(r.read_bits(bits)?).unwrap_or(0);
            if bottom_too {
                s.delta_pic_order_cnt_bottom = parts::delta(r)?;
            }
        }
        PicOrderCntType::Cycle {
            delta_pic_order_always_zero: false,
            ..
        } => {
            s.delta_pic_order_cnt[0] = parts::delta(r)?;
            if bottom_too {
                s.delta_pic_order_cnt[1] = parts::delta(r)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// From `direct_spatial_mv_pred_flag` to the prediction weight table.
fn lists_and_weights(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    pps: &Pps,
) -> Result<(), Error> {
    let kind = s.kind();
    if kind == SliceKind::B {
        s.direct_spatial_mv_pred = r.read_bit()?;
    }
    if matches!(kind, SliceKind::I | SliceKind::Si) {
        return Ok(());
    }
    let b = kind == SliceKind::B;
    s.num_ref_idx_l0_active_minus1 = pps.num_ref_idx_l0_default_active_minus1;
    if b {
        s.num_ref_idx_l1_active_minus1 = pps.num_ref_idx_l1_default_active_minus1;
    }
    s.num_ref_idx_active_override = r.read_bit()?;
    if s.num_ref_idx_active_override {
        s.num_ref_idx_l0_active_minus1 = ranged(r.read_ue()?, 31, "too many references")?;
        if b {
            s.num_ref_idx_l1_active_minus1 = ranged(r.read_ue()?, 31, "too many references")?;
        }
    }
    let most = if s.field_pic { 31 } else { 15 };
    if s.num_ref_idx_l0_active_minus1
        .max(s.num_ref_idx_l1_active_minus1)
        > most
    {
        return Err(invalid("more references than a frame may have"));
    }
    let l0 = u32::from(s.num_ref_idx_l0_active_minus1) + 1;
    let l1 = if b {
        u32::from(s.num_ref_idx_l1_active_minus1) + 1
    } else {
        0
    };
    let max_pic_num = sps.max_frame_num() << u32::from(s.field_pic);
    (s.ref_pic_list_modification_l0, s.modifications_l0) =
        parts::modifications(r, l0, max_pic_num)?;
    if b {
        (s.ref_pic_list_modification_l1, s.modifications_l1) =
            parts::modifications(r, l1, max_pic_num)?;
    }
    let explicit = if b {
        pps.weighted_bipred_idc == 1
    } else {
        pps.weighted_pred
    };
    if explicit {
        let chroma = sps.chroma_array_type() != 0;
        s.pred_weight_table = Some(parts::pred_weight_table(r, l0, l1, chroma)?);
    }
    Ok(())
}

/// A slice header with the fields before the parameter sets' choices, the rest 0.
pub(super) fn blank(
    nal_ref_idc: u8,
    idr: bool,
    first_mb_in_slice: u32,
    slice_type: u8,
    pic_parameter_set_id: u8,
) -> SliceHeader {
    SliceHeader {
        nal_ref_idc,
        idr,
        first_mb_in_slice,
        slice_type,
        pic_parameter_set_id,
        colour_plane_id: 0,
        frame_num: 0,
        field_pic: false,
        bottom_field: false,
        idr_pic_id: 0,
        pic_order_cnt_lsb: 0,
        delta_pic_order_cnt_bottom: 0,
        delta_pic_order_cnt: [0; 2],
        redundant_pic_cnt: 0,
        direct_spatial_mv_pred: false,
        num_ref_idx_active_override: false,
        num_ref_idx_l0_active_minus1: 0,
        num_ref_idx_l1_active_minus1: 0,
        ref_pic_list_modification_l0: false,
        modifications_l0: Vec::new(),
        ref_pic_list_modification_l1: false,
        modifications_l1: Vec::new(),
        pred_weight_table: None,
        dec_ref_pic_marking: None,
        cabac_init_idc: 0,
        slice_qp_delta: 0,
        sp_for_switch: false,
        slice_qs_delta: 0,
        disable_deblocking_filter_idc: 0,
        slice_alpha_c0_offset_div2: 0,
        slice_beta_offset_div2: 0,
        slice_group_change_cycle: 0,
        header_bits: 0,
        data_bit_offset: 0,
    }
}

/// A QP delta whose sum with `base` lands in `low` to 51.
fn delta_within(delta: i64, base: i64, low: i64, what: &'static str) -> Result<i8, Error> {
    (low..=51)
        .contains(&base.saturating_add(delta))
        .then(|| i8::try_from(delta).ok())
        .flatten()
        .ok_or(invalid(what))
}

fn deblocking_offset(r: &mut BitReader<'_>) -> Result<i8, Error> {
    let value = r.read_se()?;
    (-6..=6)
        .contains(&value)
        .then(|| i8::try_from(value).ok())
        .flatten()
        .ok_or(invalid("a deblocking offset past 6"))
}

/// `slice_group_change_cycle`: Ceil(Log2(PicSizeInMapUnits ÷ SliceGroupChangeRate + 1)) bits,
/// at most Ceil(PicSizeInMapUnits ÷ SliceGroupChangeRate).
fn change_cycle(r: &mut BitReader<'_>, sps: &Sps, rate_minus1: u32) -> Result<u32, Error> {
    let units = u64::from(sps.pic_size_in_map_units());
    let rate = u64::from(rate_minus1) + 1;
    // The fewest bits whose values reach units ÷ rate, unrounded: 2^bits × rate ≥ units + rate.
    let mut bits = 0;
    while (rate << bits) < units + rate {
        bits += 1;
    }
    let cycle = r.read_bits(bits)?;
    if cycle > units.div_ceil(rate) {
        return Err(invalid("a slice group change cycle past the picture"));
    }
    u32::try_from(cycle).map_err(|_| invalid("a slice group change cycle past the picture"))
}

/// Where bit `bits` of the RBSP taken out of `payload` sits in `payload` itself, counting the
/// emulation prevention bytes [`rbsp`] takes out before it.
fn escaped_bits(payload: &[u8], bits: u64) -> u64 {
    let target = bits / 8;
    let (mut kept, mut zeros) = (0u64, 0);
    for (i, &byte) in payload.iter().enumerate() {
        if zeros >= 2 && byte == 0x03 {
            zeros = 0;
            continue;
        }
        if kept == target {
            return u64::try_from(i).unwrap_or(u64::MAX) * 8 + bits % 8;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        kept += 1;
    }
    u64::try_from(payload.len()).unwrap_or(u64::MAX) * 8 + bits % 8
}

#[cfg(test)]
mod tests;
