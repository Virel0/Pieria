//! HEVC slice segment headers (ITU-T H.265, 7.3.6 and 7.4.7), up to where the slice segment
//! data starts.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::pps::Pps;
use super::rps::{self, ShortTermRps};
use super::sps::{Ranges, Sps};
use super::unit::{NalHeader, base_layer};
use crate::invalid;

mod parts;

pub use parts::{LongTermPic, PredWeight, PredWeightTable};

/// What a slice is coded as (table 7-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceType {
    /// Predicted from two lists: `slice_type` 0.
    B,
    /// Predicted from one list: 1.
    P,
    /// Intra only: 2.
    I,
}

impl SliceType {
    /// The `slice_type` syntax element.
    pub fn idc(self) -> u8 {
        match self {
            Self::B => 0,
            Self::P => 1,
            Self::I => 2,
        }
    }
}

/// Every field of an HEVC slice segment header, with the syntax elements' names and values, as
/// [`Sps`] keeps them. Fields a segment doesn't send hold what 7.4.7 infers for them: a
/// dependent slice segment's, those of the slice's first, independent segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
    /// Its NAL unit's header: the picture's type and temporal sub-layer.
    pub nal: NalHeader,
    /// `first_slice_segment_in_pic_flag`.
    pub first_slice_segment_in_pic: bool,
    /// `no_output_of_prior_pics_flag`, in IRAP pictures.
    pub no_output_of_prior_pics: bool,
    /// `slice_pic_parameter_set_id`, 0 to 63.
    pub slice_pic_parameter_set_id: u8,
    /// `dependent_slice_segment_flag`.
    pub dependent_slice_segment: bool,
    /// `slice_segment_address`, below `PicSizeInCtbsY`.
    pub slice_segment_address: u32,
    /// `slice_type`.
    pub slice_type: SliceType,
    /// `pic_output_flag`, inferred set when not sent.
    pub pic_output_flag: bool,
    /// `colour_plane_id`, 0 to 2, when colour planes are coded apart.
    pub colour_plane_id: u8,
    /// `slice_pic_order_cnt_lsb`, 0 in IDR pictures.
    pub slice_pic_order_cnt_lsb: u32,
    /// `short_term_ref_pic_set_sps_flag`.
    pub short_term_ref_pic_set_sps_flag: bool,
    /// `short_term_ref_pic_set_idx`.
    pub short_term_ref_pic_set_idx: u8,
    /// The slice's own short-term set, if it sends one (`short_term_ref_pic_set_sps_flag` 0 in
    /// a picture that isn't IDR).
    pub short_term_ref_pic_set: Option<ShortTermRps>,
    /// The bits of the slice's own `st_ref_pic_set( )`: Vulkan Video's
    /// `NumBitsForSTRefPicSetInSlice` and VA-API's `st_rps_bits`.
    pub st_rps_bits: u32,
    /// `num_long_term_sps`.
    pub num_long_term_sps: u8,
    /// The long-term pictures, `num_long_term_sps` from the sequence's candidates first, then
    /// `num_long_term_pics` given here.
    pub long_term: Vec<LongTermPic>,
    /// `slice_temporal_mvp_enabled_flag`.
    pub slice_temporal_mvp_enabled: bool,
    /// `slice_sao_luma_flag`.
    pub slice_sao_luma: bool,
    /// `slice_sao_chroma_flag`.
    pub slice_sao_chroma: bool,
    /// `num_ref_idx_active_override_flag`.
    pub num_ref_idx_active_override: bool,
    /// `num_ref_idx_l0_active_minus1`, 0 to 14, sent or the picture parameter set's default;
    /// 0 in I slices.
    pub num_ref_idx_l0_active_minus1: u8,
    /// `num_ref_idx_l1_active_minus1`, likewise; 0 but in B slices.
    pub num_ref_idx_l1_active_minus1: u8,
    /// `list_entry_l0[ i ]`, if `ref_pic_list_modification_flag_l0` is set.
    pub list_entry_l0: Option<Vec<u8>>,
    /// `list_entry_l1[ i ]`, if `ref_pic_list_modification_flag_l1` is set.
    pub list_entry_l1: Option<Vec<u8>>,
    /// `mvd_l1_zero_flag`.
    pub mvd_l1_zero: bool,
    /// `cabac_init_flag`.
    pub cabac_init: bool,
    /// `collocated_from_l0_flag`, inferred set when not sent.
    pub collocated_from_l0: bool,
    /// `collocated_ref_idx`.
    pub collocated_ref_idx: u8,
    /// The prediction weight table, if the slice sends one.
    pub pred_weight_table: Option<PredWeightTable>,
    /// `five_minus_max_num_merge_cand`, 0 to 4.
    pub five_minus_max_num_merge_cand: u8,
    /// `slice_qp_delta`.
    pub slice_qp_delta: i8,
    /// `slice_cb_qp_offset`, −12 to 12.
    pub slice_cb_qp_offset: i8,
    /// `slice_cr_qp_offset`, −12 to 12.
    pub slice_cr_qp_offset: i8,
    /// `cu_chroma_qp_offset_enabled_flag`.
    pub cu_chroma_qp_offset_enabled: bool,
    /// `deblocking_filter_override_flag`.
    pub deblocking_filter_override: bool,
    /// `slice_deblocking_filter_disabled_flag`, the picture parameter set's when not sent.
    pub slice_deblocking_filter_disabled: bool,
    /// `slice_beta_offset_div2`, −6 to 6, the picture parameter set's when not sent.
    pub slice_beta_offset_div2: i8,
    /// `slice_tc_offset_div2`, likewise.
    pub slice_tc_offset_div2: i8,
    /// `slice_loop_filter_across_slices_enabled_flag`, the picture parameter set's when not
    /// sent.
    pub slice_loop_filter_across_slices_enabled: bool,
    /// `offset_len_minus1`, 0 to 31.
    pub offset_len_minus1: u8,
    /// `entry_point_offset_minus1[ i ]`, `num_entry_point_offsets` of them.
    pub entry_point_offset_minus1: Vec<u32>,
    /// `slice_segment_header_extension_length`, 0 to 256: bytes passed over.
    pub slice_segment_header_extension_length: u16,
    /// Where `slice_segment_data()` starts: the bits of the header, counted from the start of
    /// the NAL unit's two-byte header with the emulation prevention bytes taken out; a whole
    /// number of bytes, as the header ends byte-aligned.
    pub header_bits: u64,
    /// The same place counted in bytes of the NAL unit as stored, emulation prevention bytes
    /// included, as VA-API's `slice_data_byte_offset` counts it.
    pub data_offset: u64,
}

impl SliceHeader {
    /// `NumPicTotalCurr` (7-57): the pictures of the reference picture set the picture may
    /// refer to, given the short-term set it uses.
    pub fn num_pic_total_curr(&self, sps: &Sps) -> usize {
        let used = self.short_term_set(sps).map_or(0, |set| {
            set.negative
                .iter()
                .chain(&set.positive)
                .filter(|e| e.used_by_curr_pic)
                .count()
        });
        used + self
            .long_term
            .iter()
            .filter(|l| l.used_by_curr_pic_lt)
            .count()
    }

    /// The short-term set the picture uses: its own, or the sequence's it names; None in an
    /// IDR picture.
    pub fn short_term_set<'a>(&'a self, sps: &'a Sps) -> Option<&'a ShortTermRps> {
        if self.nal.is_idr() {
            None
        } else if self.short_term_ref_pic_set_sps_flag {
            sps.short_term_ref_pic_sets
                .get(usize::from(self.short_term_ref_pic_set_idx))
        } else {
            self.short_term_ref_pic_set.as_ref()
        }
    }
}

/// The `slice_pic_parameter_set_id` of the slice segment in `nal`, to find the parameter sets
/// [`parse_slice_header`] needs.
pub fn slice_pps_id(nal: &[u8]) -> Result<u8, Error> {
    let (header, data) = base_layer(nal, accept, NOT_SLICE)?;
    let mut r = BitReader::new(&data);
    r.skip_bits(1)?;
    if header.is_irap() {
        r.skip_bits(1)?;
    }
    Ranges::Checked.small(r.read_ue()?, 63, "a picture parameter set ID past 63")
}

fn accept(t: u8) -> bool {
    NalHeader {
        nal_unit_type: t,
        nuh_layer_id: 0,
        temporal_id: 0,
    }
    .is_slice()
}

const NOT_SLICE: &str = "a NAL unit that isn't a slice segment";

/// Reads the header of the slice segment in `nal`, a whole NAL unit with its two-byte header,
/// of the base layer. `pps` is the picture parameter set it names and `sps` the sequence
/// parameter set that one names; a dependent slice segment takes most of its fields from
/// `independent`, the header of the independent segment its slice starts with. Entry points
/// are held within `limits`.
pub fn parse_slice_header(
    nal: &[u8],
    sps: &Sps,
    pps: &Pps,
    independent: Option<&SliceHeader>,
    limits: &Limits,
) -> Result<SliceHeader, Error> {
    let (header, data) = base_layer(nal, accept, NOT_SLICE)?;
    if pps.pps_seq_parameter_set_id != sps.sps_seq_parameter_set_id {
        return Err(invalid("a slice given other parameter sets than it names"));
    }
    let mut r = BitReader::new(&data);
    let first = r.read_bit()?;
    let no_output_of_prior_pics = header.is_irap() && r.read_bit()?;
    let pps_id = Ranges::Checked.small(r.read_ue()?, 63, "a picture parameter set ID past 63")?;
    if pps_id != pps.pps_pic_parameter_set_id {
        return Err(invalid("a slice given other parameter sets than it names"));
    }
    let mut dependent = false;
    let mut address = 0;
    if !first {
        dependent = pps.dependent_slice_segments_enabled && r.read_bit()?;
        address = parts::address(&mut r, sps)?;
    }
    let mut s = if dependent {
        let Some(slice) = independent.filter(|s| s.nal == header) else {
            return Err(invalid("a dependent slice segment without its slice"));
        };
        // Every segment of a picture names the same picture parameter set (7.4.7.1).
        if slice.slice_pic_parameter_set_id != pps_id {
            return Err(invalid(
                "a dependent slice segment naming other sets than its slice",
            ));
        }
        slice.clone()
    } else {
        independent_part(&mut r, header, sps, pps)?
    };
    s.nal = header;
    s.first_slice_segment_in_pic = first;
    s.no_output_of_prior_pics = no_output_of_prior_pics;
    s.dependent_slice_segment = dependent;
    s.slice_segment_address = address;
    s.entry_point_offset_minus1 = Vec::new();
    s.offset_len_minus1 = 0;
    if pps.tiles.is_some() || pps.entropy_coding_sync_enabled {
        parts::entry_points(&mut r, &mut s, sps, pps, limits)?;
    }
    if pps.slice_segment_header_extension_present {
        let length = r.read_ue()?;
        if length > 256 {
            return Err(invalid("a slice header extension past 256 bytes"));
        }
        r.skip_bits(length * 8)?;
        s.slice_segment_header_extension_length = u16::try_from(length).unwrap_or(0);
    }
    if !r.read_bit()? {
        return Err(invalid("a slice header not ending in its alignment bit"));
    }
    r.align_to_byte();
    s.header_bits = 16 + r.position();
    s.data_offset = 2 + crate::nal::escaped_length(nal.get(2..).unwrap_or(&[]), r.position() / 8);
    Ok(s)
}

/// The fields of an independent slice segment, from `slice_reserved_flag` to
/// `slice_loop_filter_across_slices_enabled_flag`.
fn independent_part(
    r: &mut BitReader<'_>,
    nal: NalHeader,
    sps: &Sps,
    pps: &Pps,
) -> Result<SliceHeader, Error> {
    r.skip_bits(u64::from(pps.num_extra_slice_header_bits))?; // slice_reserved_flag
    let slice_type = match r.read_ue()? {
        0 => SliceType::B,
        1 => SliceType::P,
        2 => SliceType::I,
        _ => return Err(invalid("a slice type past 2")),
    };
    let buffering = sps
        .sub_layer_ordering
        .get(usize::from(nal.temporal_id))
        .ok_or(invalid("a slice of a sub-layer the sequence doesn't have"))?;
    if slice_type != SliceType::I && (nal.is_irap() || buffering.max_dec_pic_buffering_minus1 == 0)
    {
        return Err(invalid("an inter slice with nothing to refer to"));
    }
    let mut s = blank(nal, slice_type, pps);
    if pps.output_flag_present {
        s.pic_output_flag = r.read_bit()?;
    }
    if sps.separate_colour_plane {
        s.colour_plane_id = Ranges::Checked.small(r.read_bits(2)?, 2, "a colour plane past 2")?;
    }
    if !nal.is_idr() {
        // Sets and long-term pictures are bounded by the highest sub-layer's buffer (7.4.7.1,
        // 7.4.8): a lower sub-layer's picture may keep pictures of higher ones for later.
        let max = sps.highest_ordering().max_dec_pic_buffering_minus1;
        reference_sets(r, &mut s, sps, max)?;
    }
    if sps.sample_adaptive_offset_enabled {
        s.slice_sao_luma = r.read_bit()?;
        if sps.chroma_array_type() != 0 {
            s.slice_sao_chroma = r.read_bit()?;
        }
    }
    if slice_type != SliceType::I {
        parts::inter(r, &mut s, sps, pps)?;
    }
    parts::quantisation_and_filters(r, &mut s, sps, pps)?;
    Ok(s)
}

/// A header with the fields an I slice of `pps` doesn't send set as 7.4.7 infers them.
fn blank(nal: NalHeader, slice_type: SliceType, pps: &Pps) -> SliceHeader {
    let deblocking = pps.deblocking.unwrap_or(super::Deblocking {
        deblocking_filter_override_enabled: false,
        pps_deblocking_filter_disabled: false,
        pps_beta_offset_div2: 0,
        pps_tc_offset_div2: 0,
    });
    SliceHeader {
        nal,
        first_slice_segment_in_pic: true,
        no_output_of_prior_pics: false,
        slice_pic_parameter_set_id: pps.pps_pic_parameter_set_id,
        dependent_slice_segment: false,
        slice_segment_address: 0,
        slice_type,
        pic_output_flag: true,
        colour_plane_id: 0,
        slice_pic_order_cnt_lsb: 0,
        short_term_ref_pic_set_sps_flag: false,
        short_term_ref_pic_set_idx: 0,
        short_term_ref_pic_set: None,
        st_rps_bits: 0,
        num_long_term_sps: 0,
        long_term: Vec::new(),
        slice_temporal_mvp_enabled: false,
        slice_sao_luma: false,
        slice_sao_chroma: false,
        num_ref_idx_active_override: false,
        num_ref_idx_l0_active_minus1: 0,
        num_ref_idx_l1_active_minus1: 0,
        list_entry_l0: None,
        list_entry_l1: None,
        mvd_l1_zero: false,
        cabac_init: false,
        collocated_from_l0: true,
        collocated_ref_idx: 0,
        pred_weight_table: None,
        five_minus_max_num_merge_cand: 0,
        slice_qp_delta: 0,
        slice_cb_qp_offset: 0,
        slice_cr_qp_offset: 0,
        cu_chroma_qp_offset_enabled: false,
        deblocking_filter_override: false,
        slice_deblocking_filter_disabled: deblocking.pps_deblocking_filter_disabled,
        slice_beta_offset_div2: deblocking.pps_beta_offset_div2,
        slice_tc_offset_div2: deblocking.pps_tc_offset_div2,
        slice_loop_filter_across_slices_enabled: pps.pps_loop_filter_across_slices_enabled,
        offset_len_minus1: 0,
        entry_point_offset_minus1: Vec::new(),
        slice_segment_header_extension_length: 0,
        header_bits: 0,
        data_offset: 0,
    }
}

/// From `slice_pic_order_cnt_lsb` to `slice_temporal_mvp_enabled_flag`: the picture's order
/// count and reference picture set. `buffering` is `sps_max_dec_pic_buffering_minus1` of the
/// slice's sub-layer.
fn reference_sets(
    r: &mut BitReader<'_>,
    s: &mut SliceHeader,
    sps: &Sps,
    buffering: u8,
) -> Result<(), Error> {
    let lsb_bits = u32::from(sps.log2_max_pic_order_cnt_lsb_minus4) + 4;
    s.slice_pic_order_cnt_lsb = u32::try_from(r.read_bits(lsb_bits)?).unwrap_or(0);
    s.short_term_ref_pic_set_sps_flag = r.read_bit()?;
    let count = sps.short_term_ref_pic_sets.len();
    if !s.short_term_ref_pic_set_sps_flag {
        let start = r.position();
        let set = rps::read(r, count, &sps.short_term_ref_pic_sets, true, buffering)?;
        s.st_rps_bits = u32::try_from(r.position() - start).unwrap_or(u32::MAX);
        s.short_term_ref_pic_set = Some(set);
    } else if count == 0 {
        return Err(invalid("a slice naming a set its sequence doesn't have"));
    } else if count > 1 {
        let idx = r.read_bits(parts::ceil_log2(count))?;
        s.short_term_ref_pic_set_idx =
            u8::try_from(idx)
                .ok()
                .filter(|&i| usize::from(i) < count)
                .ok_or(invalid("a slice naming a set its sequence doesn't have"))?;
    }
    if sps.long_term_ref_pics.is_some() {
        let short = s
            .short_term_set(sps)
            .map_or(0, ShortTermRps::num_delta_pocs);
        parts::long_term(r, s, sps, usize::from(buffering).saturating_sub(short))?;
    }
    if sps.sps_temporal_mvp_enabled {
        s.slice_temporal_mvp_enabled = r.read_bit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
