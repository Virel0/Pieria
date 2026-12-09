//! The parts of a slice segment header with structure of their own: its address, long-term
//! pictures, what inter slices send (lists, collocated picture, weights), QPs and filters, and
//! entry points.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::{SliceHeader, SliceType};
use crate::hevc::pps::{Pps, chroma_offset, deblocking_offset};
use crate::hevc::sps::{Ranges, Sps};
use crate::{invalid, small};

/// A long-term picture of a slice's reference picture set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongTermPic {
    /// `lt_idx_sps[ i ]`: which of the sequence's candidates it is, for the first
    /// `num_long_term_sps`; 0 for the others.
    pub lt_idx_sps: u8,
    /// `PocLsbLt[ i ]`: the candidate's `lt_ref_pic_poc_lsb_sps`, or `poc_lsb_lt[ i ]`.
    pub poc_lsb_lt: u32,
    /// `UsedByCurrPicLt[ i ]`.
    pub used_by_curr_pic_lt: bool,
    /// `delta_poc_msb_present_flag[ i ]`.
    pub delta_poc_msb_present: bool,
    /// `delta_poc_msb_cycle_lt[ i ]` as sent, 0 when not.
    pub delta_poc_msb_cycle_lt: u32,
}

/// One list entry's weights in a [`PredWeightTable`], each pair if sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PredWeight {
    /// `delta_luma_weight_lX[ i ]` and `luma_offset_lX[ i ]`, if `luma_weight_lX_flag[ i ]`.
    pub luma: Option<(i16, i32)>,
    /// `delta_chroma_weight_lX[ i ][ j ]` and `delta_chroma_offset_lX[ i ][ j ]` for Cb and
    /// Cr, if `chroma_weight_lX_flag[ i ]`.
    pub chroma: Option<[(i16, i32); 2]>,
}

/// `pred_weight_table( )` (7.3.6.3): explicit weighted prediction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PredWeightTable {
    /// `luma_log2_weight_denom`, 0 to 7.
    pub luma_log2_weight_denom: u8,
    /// `delta_chroma_log2_weight_denom`, keeping the chroma denominator within 0 to 7.
    pub delta_chroma_log2_weight_denom: i8,
    /// List 0's entries, `num_ref_idx_l0_active_minus1` + 1 of them.
    pub l0: Vec<PredWeight>,
    /// List 1's, in B slices.
    pub l1: Vec<PredWeight>,
}

/// `Ceil( Log2( n ) )`, the bits of a field naming one of `n` things.
pub(super) fn ceil_log2(n: usize) -> u32 {
    usize::BITS - n.saturating_sub(1).leading_zeros()
}

/// `slice_segment_address`, below `PicSizeInCtbsY`.
pub(super) fn address(r: &mut BitReader<'_>, sps: &Sps) -> Result<u32, Error> {
    let size = sps.pic_size_in_ctbs();
    let bits = ceil_log2(usize::try_from(size).unwrap_or(usize::MAX));
    let address = u32::try_from(r.read_bits(bits)?).unwrap_or(u32::MAX);
    if address >= size {
        return Err(invalid("a slice segment starting past its picture"));
    }
    Ok(address)
}

/// The long-term pictures: from the sequence's candidates, then given here, together at most
/// `room` (the buffer less the short-term set).
pub(super) fn long_term(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    room: usize,
) -> Result<(), Error> {
    let candidates = sps.long_term_ref_pics.as_deref().unwrap_or(&[]);
    let from_sps = if candidates.is_empty() {
        0
    } else {
        usize::try_from(r.read_ue()?).unwrap_or(usize::MAX)
    };
    if from_sps > candidates.len() {
        return Err(invalid("more long-term pictures than the sequence has"));
    }
    let given = usize::try_from(r.read_ue()?).unwrap_or(usize::MAX);
    if from_sps.saturating_add(given) > room {
        return Err(invalid("more reference pictures than the buffer holds"));
    }
    s.num_long_term_sps = u8::try_from(from_sps).unwrap_or(0);
    let lsb_bits = u32::from(sps.log2_max_pic_order_cnt_lsb_minus4) + 4;
    let most_cycle = 1u64 << (32 - lsb_bits);
    for i in 0..from_sps + given {
        let mut pic = LongTermPic {
            lt_idx_sps: 0,
            poc_lsb_lt: 0,
            used_by_curr_pic_lt: false,
            delta_poc_msb_present: false,
            delta_poc_msb_cycle_lt: 0,
        };
        if i < from_sps {
            if candidates.len() > 1 {
                let idx = r.read_bits(ceil_log2(candidates.len()))?;
                pic.lt_idx_sps = u8::try_from(idx).unwrap_or(u8::MAX);
            }
            let c = candidates
                .get(usize::from(pic.lt_idx_sps))
                .ok_or(invalid("a long-term picture the sequence doesn't have"))?;
            pic.poc_lsb_lt = u32::from(c.lt_ref_pic_poc_lsb_sps);
            pic.used_by_curr_pic_lt = c.used_by_curr_pic_lt_sps;
        } else {
            pic.poc_lsb_lt = u32::try_from(r.read_bits(lsb_bits)?).unwrap_or(0);
            pic.used_by_curr_pic_lt = r.read_bit()?;
        }
        pic.delta_poc_msb_present = r.read_bit()?;
        if pic.delta_poc_msb_present {
            let cycle = r.read_ue()?;
            if cycle > most_cycle {
                return Err(invalid("a long-term picture further away than 2^32"));
            }
            pic.delta_poc_msb_cycle_lt = u32::try_from(cycle).unwrap_or(u32::MAX);
        }
        s.long_term.push(pic);
    }
    Ok(())
}

/// What P and B slices send: active references, list modifications, the collocated picture,
/// weights and merge candidates.
pub(super) fn inter(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    pps: &Pps,
) -> Result<(), Error> {
    let b = s.slice_type == SliceType::B;
    s.num_ref_idx_l0_active_minus1 = pps.num_ref_idx_l0_default_active_minus1;
    s.num_ref_idx_l1_active_minus1 = if b {
        pps.num_ref_idx_l1_default_active_minus1
    } else {
        0
    };
    s.num_ref_idx_active_override = r.read_bit()?;
    if s.num_ref_idx_active_override {
        s.num_ref_idx_l0_active_minus1 = Ranges::Checked.small(r.read_ue()?, 14, REFS)?;
        if b {
            s.num_ref_idx_l1_active_minus1 = Ranges::Checked.small(r.read_ue()?, 14, REFS)?;
        }
    }
    let total = s.num_pic_total_curr(sps);
    if total == 0 {
        return Err(invalid("an inter slice with nothing to refer to"));
    }
    if pps.lists_modification_present && total > 1 {
        s.list_entry_l0 = list_entries(r, s.num_ref_idx_l0_active_minus1, total)?;
        if b {
            s.list_entry_l1 = list_entries(r, s.num_ref_idx_l1_active_minus1, total)?;
        }
    }
    if b {
        s.mvd_l1_zero = r.read_bit()?;
    }
    if pps.cabac_init_present {
        s.cabac_init = r.read_bit()?;
    }
    if s.slice_temporal_mvp_enabled {
        if b {
            s.collocated_from_l0 = r.read_bit()?;
        }
        let active = if s.collocated_from_l0 {
            s.num_ref_idx_l0_active_minus1
        } else {
            s.num_ref_idx_l1_active_minus1
        };
        if active > 0 {
            let what = "a collocated picture past the list";
            s.collocated_ref_idx = Ranges::Checked.small(r.read_ue()?, active, what)?;
        }
    }
    if (pps.weighted_pred && !b) || (pps.weighted_bipred && b) {
        s.pred_weight_table = Some(weights(r, s, sps)?);
    }
    let merge = r.read_ue()?;
    s.five_minus_max_num_merge_cand = Ranges::Checked.small(merge, 4, "no merge candidates")?;
    Ok(())
}

const REFS: &str = "more than 15 active references";

/// `ref_pic_list_modification_flag_lX` and, if set, `list_entry_lX[ i ]` for each active
/// reference, each below `total` (`NumPicTotalCurr`).
fn list_entries(
    r: &mut BitReader<'_>,
    active_minus1: u8,
    total: usize,
) -> Result<Option<Vec<u8>>, Error> {
    if !r.read_bit()? {
        return Ok(None);
    }
    let bits = ceil_log2(total);
    let mut entries = Vec::with_capacity(usize::from(active_minus1) + 1);
    for _ in 0..=active_minus1 {
        let entry = usize::try_from(r.read_bits(bits)?).unwrap_or(usize::MAX);
        if entry >= total {
            return Err(invalid("a list entry past the reference picture set"));
        }
        entries.push(u8::try_from(entry).unwrap_or(0));
    }
    Ok(Some(entries))
}

/// `pred_weight_table( )`. Every entry may send weights: an entry naming a picture with the
/// current picture's order count, which would send none, needs the screen content coding
/// extension or another layer, both refused before this.
fn weights(r: &mut BitReader<'_>, s: &SliceHeader, sps: &Sps) -> Result<PredWeightTable, Error> {
    let chroma = sps.chroma_array_type() != 0;
    let mut t = PredWeightTable {
        luma_log2_weight_denom: Ranges::Checked.small(r.read_ue()?, 7, DENOM)?,
        ..PredWeightTable::default()
    };
    if chroma {
        let delta = r.read_se()?;
        let denom = i64::from(t.luma_log2_weight_denom) + delta;
        if !(0..=7).contains(&denom) {
            return Err(invalid(DENOM));
        }
        t.delta_chroma_log2_weight_denom = i8::try_from(delta).unwrap_or(0);
    }
    let high = sps
        .range_extension
        .is_some_and(|e| e.high_precision_offsets_enabled);
    let half =
        |depth_minus8: u8| -> i64 { 1 << if high { u32::from(depth_minus8) + 7 } else { 7 } };
    let (luma_half, chroma_half) = (
        half(sps.bit_depth_luma_minus8),
        half(sps.bit_depth_chroma_minus8),
    );
    let ranges = (luma_half, chroma_half);
    t.l0 = entries(r, s.num_ref_idx_l0_active_minus1, chroma, ranges)?;
    if s.slice_type == SliceType::B {
        t.l1 = entries(r, s.num_ref_idx_l1_active_minus1, chroma, ranges)?;
    }
    Ok(t)
}

/// One list's weights: its flags, then each entry's values, the offsets within `luma_half` and
/// four times `chroma_half` either way.
fn entries(
    r: &mut BitReader<'_>,
    active_minus1: u8,
    chroma: bool,
    (luma_half, chroma_half): (i64, i64),
) -> Result<Vec<PredWeight>, Error> {
    let count = usize::from(active_minus1) + 1;
    let mut flags = vec![(false, false); count];
    for f in &mut flags {
        f.0 = r.read_bit()?;
    }
    if chroma {
        for f in &mut flags {
            f.1 = r.read_bit()?;
        }
    }
    let pair = |r: &mut BitReader<'_>, half: i64| -> Result<(i16, i32), Error> {
        let weight = weight(r.read_se()?)?;
        let offset = r.read_se()?;
        if !(-half..half).contains(&offset) {
            return Err(invalid(OFFSET));
        }
        Ok((weight, i32::try_from(offset).unwrap_or(0)))
    };
    let mut out = Vec::with_capacity(count);
    for (luma_flag, chroma_flag) in flags {
        let mut w = PredWeight::default();
        if luma_flag {
            w.luma = Some(pair(r, luma_half)?);
        }
        if chroma_flag {
            w.chroma = Some([pair(r, 4 * chroma_half)?, pair(r, 4 * chroma_half)?]);
        }
        out.push(w);
    }
    Ok(out)
}

const DENOM: &str = "a weight denominator past 2^7";
const OFFSET: &str = "a prediction offset out of range";

/// A weight's difference from its denominator, −128 to 127.
fn weight(value: i64) -> Result<i16, Error> {
    if (-128..=127).contains(&value) {
        Ok(i16::try_from(value).unwrap_or(0))
    } else {
        Err(invalid("a prediction weight out of range"))
    }
}

/// From `slice_qp_delta` to `slice_loop_filter_across_slices_enabled_flag`.
pub(super) fn quantisation_and_filters(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    pps: &Pps,
) -> Result<(), Error> {
    let qp_bd_offset = 6 * i64::from(sps.bit_depth_luma_minus8);
    let base = 26 + i64::from(pps.init_qp_minus26);
    let delta = r.read_se()?;
    if !(-qp_bd_offset..=51).contains(&base.saturating_add(delta)) {
        return Err(invalid("a slice QP out of range"));
    }
    s.slice_qp_delta = i8::try_from(delta).unwrap_or(0);
    if pps.pps_slice_chroma_qp_offsets_present {
        s.slice_cb_qp_offset = chroma_offset(r.read_se()?)?;
        s.slice_cr_qp_offset = chroma_offset(r.read_se()?)?;
        let sum = |a: i8, b: i8| chroma_offset(i64::from(a) + i64::from(b));
        sum(s.slice_cb_qp_offset, pps.pps_cb_qp_offset)?;
        sum(s.slice_cr_qp_offset, pps.pps_cr_qp_offset)?;
    }
    if pps
        .range_extension
        .as_ref()
        .is_some_and(|e| e.chroma_qp_offset_list.is_some())
    {
        s.cu_chroma_qp_offset_enabled = r.read_bit()?;
    }
    if pps
        .deblocking
        .is_some_and(|d| d.deblocking_filter_override_enabled)
    {
        s.deblocking_filter_override = r.read_bit()?;
    }
    if s.deblocking_filter_override {
        s.slice_deblocking_filter_disabled = r.read_bit()?;
        if !s.slice_deblocking_filter_disabled {
            s.slice_beta_offset_div2 = deblocking_offset(r.read_se()?)?;
            s.slice_tc_offset_div2 = deblocking_offset(r.read_se()?)?;
        }
    }
    let filtered = s.slice_sao_luma || s.slice_sao_chroma || !s.slice_deblocking_filter_disabled;
    if pps.pps_loop_filter_across_slices_enabled && filtered {
        s.slice_loop_filter_across_slices_enabled = r.read_bit()?;
    }
    Ok(())
}

/// `num_entry_point_offsets` and the offsets: at most one per tile, per row of blocks, or per
/// row of each tile column, as tiles and wavefronts allow (7.4.7.1), and within `limits`.
pub(super) fn entry_points(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    pps: &Pps,
    limits: &Limits,
) -> Result<(), Error> {
    let rows = u64::from(sps.pic_height_in_ctbs());
    let most = match (&pps.tiles, pps.entropy_coding_sync_enabled) {
        (None, _) => rows,
        (Some(t), false) => {
            (u64::from(t.num_tile_columns_minus1) + 1) * (u64::from(t.num_tile_rows_minus1) + 1)
        }
        (Some(t), true) => (u64::from(t.num_tile_columns_minus1) + 1) * rows,
    };
    let count = r.read_ue()?;
    if count >= most {
        return Err(invalid("more entry points than tiles or rows"));
    }
    limits.elements(count, 0)?;
    if count == 0 {
        return Ok(());
    }
    let len = Ranges::Checked.small(r.read_ue()?, 31, "entry point offsets past 32 bits")?;
    s.offset_len_minus1 = len;
    let mut offsets = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
    for _ in 0..count {
        offsets.push(small(r.read_bits(u32::from(len) + 1)?)?);
    }
    s.entry_point_offset_minus1 = offsets;
    Ok(())
}
