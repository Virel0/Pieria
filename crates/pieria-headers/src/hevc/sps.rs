//! HEVC sequence parameter sets in full, as a decoder needs them (ITU-T H.265, 7.3.2.2 and
//! 7.4.3.2).

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::ptl::{self, ProfileTierLevel};
use super::rps::{self, ShortTermRps};
use super::scaling::{self, ScalingLists};
use super::unit::{NalHeader, base_layer, nal_header};
use super::usability::{self, Vui};
use crate::nal::rbsp;
use crate::{SignalPlace, invalid, small};

mod parts;

pub(crate) use parts::ordering;
pub use parts::{LongTermRefPicSps, Pcm, SpsRangeExtension, SubLayerOrdering};

/// Every field of an HEVC sequence parameter set. Fields keep the syntax elements' names and
/// values (a `_minus1` field holds what the bitstream does), as the APIs that take them to a
/// GPU do; the methods give the values derived from them. Each value was checked against the
/// range 7.4.3.2 gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    /// `sps_video_parameter_set_id`, 0 to 15.
    pub sps_video_parameter_set_id: u8,
    /// `sps_max_sub_layers_minus1`, 0 to 6.
    pub sps_max_sub_layers_minus1: u8,
    /// `sps_temporal_id_nesting_flag`.
    pub sps_temporal_id_nesting: bool,
    /// The profile, tier and level.
    pub profile_tier_level: ProfileTierLevel,
    /// `sps_seq_parameter_set_id`, 0 to 15.
    pub sps_seq_parameter_set_id: u8,
    /// `chroma_format_idc`: 0 monochrome, 1 4:2:0, 2 4:2:2, 3 4:4:4.
    pub chroma_format_idc: u8,
    /// `separate_colour_plane_flag`: 4:4:4 coded as three monochrome planes.
    pub separate_colour_plane: bool,
    /// `pic_width_in_luma_samples`, a multiple of the smallest coding block.
    pub pic_width_in_luma_samples: u32,
    /// `pic_height_in_luma_samples`, likewise.
    pub pic_height_in_luma_samples: u32,
    /// `conf_win_left_offset`, `_right_`, `_top_` and `_bottom_`, in chroma samples, if
    /// `conformance_window_flag` is set.
    pub conformance_window: Option<[u32; 4]>,
    /// `bit_depth_luma_minus8`, 0 to 8.
    pub bit_depth_luma_minus8: u8,
    /// `bit_depth_chroma_minus8`, 0 to 8.
    pub bit_depth_chroma_minus8: u8,
    /// `log2_max_pic_order_cnt_lsb_minus4`, 0 to 12.
    pub log2_max_pic_order_cnt_lsb_minus4: u8,
    /// `sps_sub_layer_ordering_info_present_flag`.
    pub sps_sub_layer_ordering_info_present: bool,
    /// Each sub-layer's buffering, `sps_max_sub_layers_minus1` + 1 of them, those not sent
    /// inferred from the highest's.
    pub sub_layer_ordering: Vec<SubLayerOrdering>,
    /// `log2_min_luma_coding_block_size_minus3`.
    pub log2_min_luma_coding_block_size_minus3: u8,
    /// `log2_diff_max_min_luma_coding_block_size`: coding tree blocks are 16x16 to 64x64.
    pub log2_diff_max_min_luma_coding_block_size: u8,
    /// `log2_min_luma_transform_block_size_minus2`.
    pub log2_min_luma_transform_block_size_minus2: u8,
    /// `log2_diff_max_min_luma_transform_block_size`.
    pub log2_diff_max_min_luma_transform_block_size: u8,
    /// `max_transform_hierarchy_depth_inter`.
    pub max_transform_hierarchy_depth_inter: u8,
    /// `max_transform_hierarchy_depth_intra`.
    pub max_transform_hierarchy_depth_intra: u8,
    /// `scaling_list_enabled_flag`.
    pub scaling_list_enabled: bool,
    /// The scaling lists, if `sps_scaling_list_data_present_flag` is set.
    pub scaling_list_data: Option<ScalingLists>,
    /// `amp_enabled_flag`.
    pub amp_enabled: bool,
    /// `sample_adaptive_offset_enabled_flag`.
    pub sample_adaptive_offset_enabled: bool,
    /// The PCM fields, if `pcm_enabled_flag` is set.
    pub pcm: Option<Pcm>,
    /// The candidate short-term reference picture sets, 0 to 64 of them
    /// (`num_short_term_ref_pic_sets`).
    pub short_term_ref_pic_sets: Vec<ShortTermRps>,
    /// The candidate long-term reference pictures, 0 to 32 of them, if
    /// `long_term_ref_pics_present_flag` is set.
    pub long_term_ref_pics: Option<Vec<LongTermRefPicSps>>,
    /// `sps_temporal_mvp_enabled_flag`.
    pub sps_temporal_mvp_enabled: bool,
    /// `strong_intra_smoothing_enabled_flag`.
    pub strong_intra_smoothing_enabled: bool,
    /// The video usability information, if `vui_parameters_present_flag` is set.
    pub vui: Option<Vui>,
    /// The range extension, if `sps_range_extension_flag` is set.
    pub range_extension: Option<SpsRangeExtension>,
    /// `sps_multilayer_extension_flag`, with its one flag
    /// (`inter_view_mv_vert_constraint_flag`) if set.
    pub multilayer_extension: Option<bool>,
}

impl Sps {
    /// `ChromaArrayType`: the chroma format, or 0 when the planes are coded apart.
    pub fn chroma_array_type(&self) -> u8 {
        if self.separate_colour_plane {
            0
        } else {
            self.chroma_format_idc
        }
    }

    /// `MaxPicOrderCntLsb`.
    pub fn max_pic_order_cnt_lsb(&self) -> u32 {
        1 << (u32::from(self.log2_max_pic_order_cnt_lsb_minus4) + 4)
    }

    /// `MinCbLog2SizeY`.
    pub fn min_cb_log2_size(&self) -> u32 {
        u32::from(self.log2_min_luma_coding_block_size_minus3) + 3
    }

    /// `CtbLog2SizeY`.
    pub fn ctb_log2_size(&self) -> u32 {
        self.min_cb_log2_size() + u32::from(self.log2_diff_max_min_luma_coding_block_size)
    }

    /// `MinTbLog2SizeY`.
    pub fn min_tb_log2_size(&self) -> u32 {
        u32::from(self.log2_min_luma_transform_block_size_minus2) + 2
    }

    /// `MaxTbLog2SizeY`.
    pub fn max_tb_log2_size(&self) -> u32 {
        self.min_tb_log2_size() + u32::from(self.log2_diff_max_min_luma_transform_block_size)
    }

    /// `PicWidthInCtbsY`.
    pub fn pic_width_in_ctbs(&self) -> u32 {
        self.pic_width_in_luma_samples
            .div_ceil(1 << self.ctb_log2_size().min(31))
    }

    /// `PicHeightInCtbsY`.
    pub fn pic_height_in_ctbs(&self) -> u32 {
        self.pic_height_in_luma_samples
            .div_ceil(1 << self.ctb_log2_size().min(31))
    }

    /// `PicSizeInCtbsY`.
    pub fn pic_size_in_ctbs(&self) -> u32 {
        self.pic_width_in_ctbs()
            .saturating_mul(self.pic_height_in_ctbs())
    }

    /// The buffering of the highest sub-layer, which a decoder of every sub-layer uses
    /// (`HighestTid` = `sps_max_sub_layers_minus1`).
    pub fn highest_ordering(&self) -> SubLayerOrdering {
        self.sub_layer_ordering.last().copied().unwrap_or_default()
    }

    /// The scaling lists pictures use when their picture parameter set sends none: None when
    /// scaling lists are off, the defaults when on but not sent.
    pub fn scaling_lists(&self) -> Option<ScalingLists> {
        self.scaling_list_enabled
            .then(|| self.scaling_list_data.unwrap_or(ScalingLists::DEFAULT))
    }

    /// The width and height of the pictures output, after the conformance window (7-21 and
    /// the window's semantics, with table 6-1's subsampling).
    pub fn cropped_size(&self) -> (u32, u32) {
        let window = self.conformance_window.unwrap_or([0; 4]).map(u64::from);
        super::conformance(
            self.pic_width_in_luma_samples,
            self.pic_height_in_luma_samples,
            u32::from(self.chroma_array_type()),
            window,
        )
        .unwrap_or((0, 0))
    }
}

/// Whether values are checked against the ranges H.265 gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ranges {
    /// Refused outside them, for decoding.
    Checked,
    /// Kept as far as the fields hold them, for a probe reporting what it can: a value too
    /// large for its field is held at the field's largest, and what follows the VUI's colour
    /// description may be cut short. Such a set is never handed to a decoder.
    Unchecked,
}

impl Ranges {
    /// Refuses `what` unless `ok`, when checking.
    pub(crate) fn check(self, ok: bool, what: &'static str) -> Result<(), Error> {
        if self == Self::Checked && !ok {
            Err(invalid(what))
        } else {
            Ok(())
        }
    }

    /// A value of at most `max`, held at 255 unchecked.
    pub(crate) fn small(self, value: u64, max: u8, what: &'static str) -> Result<u8, Error> {
        self.check(value <= u64::from(max), what)?;
        Ok(u8::try_from(value).unwrap_or(u8::MAX))
    }
}

/// The `sps_seq_parameter_set_id` of the sequence parameter set in `nal`, to tell which one a
/// new set replaces before reading it.
pub fn sequence_id(nal: &[u8]) -> Result<u8, Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::SPS, NOT_SPS)?;
    let mut r = BitReader::new(&data);
    r.skip_bits(4)?;
    let sub_layers = u8::try_from(r.read_bits(3)?).unwrap_or(0);
    r.skip_bits(1)?;
    ptl::read(&mut r, sub_layers)?;
    Ranges::Checked.small(r.read_ue()?, 15, "a sequence parameter set ID past 15")
}

const NOT_SPS: &str = "a NAL unit that isn't a sequence parameter set";

/// Reads the sequence parameter set in `nal`, a whole NAL unit with its two-byte header, of the
/// base layer, checking each value against its range and holding the picture's size within
/// `limits`. Refused besides: coding tree blocks other than 16x16 to 64x64, which every profile
/// requires, and the 3D and screen content coding extensions.
pub fn parse_sequence(nal: &[u8], limits: &Limits) -> Result<Sps, Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::SPS, NOT_SPS)?;
    read(&data, limits, Ranges::Checked).map(|(s, _)| s)
}

/// Where the sequence parameter set in `nal`, a whole NAL unit of the base layer with its two-byte
/// header, says what its samples stand for.
pub fn signal_place(nal: &[u8], limits: &Limits) -> Result<SignalPlace, Error> {
    let (_, data) = base_layer(nal, |t| t == NalHeader::SPS, NOT_SPS)?;
    let (_, present) = read(&data, limits, Ranges::Checked)?;
    SignalPlace::of(&data, present)
}

/// Reads the sequence parameter set in `nal` for a probe: values outside their ranges are
/// kept, and the layer isn't checked.
pub(crate) fn read_unchecked(nal: &[u8]) -> Result<Sps, Error> {
    if nal_header(nal)?.nal_unit_type != NalHeader::SPS {
        return Err(invalid(NOT_SPS));
    }
    let data = rbsp(nal.get(2..).unwrap_or(&[]));
    read(&data, &Limits::default(), Ranges::Unchecked).map(|(s, _)| s)
}

/// Reads an SPS's RBSP, its values checked or not as `ranges` says, with the place of its
/// `vui_parameters_present_flag` in bits.
fn read(data: &[u8], limits: &Limits, ranges: Ranges) -> Result<(Sps, u64), Error> {
    let mut r = BitReader::new(data);
    let sps_video_parameter_set_id = u8::try_from(r.read_bits(4)?).unwrap_or(0);
    let sub_layers = u8::try_from(r.read_bits(3)?).unwrap_or(0);
    ranges.check(sub_layers <= 6, "more than 7 temporal sub-layers")?;
    let sps_temporal_id_nesting = r.read_bit()?;
    let profile_tier_level = ptl::read(&mut r, sub_layers)?;
    let id = ranges.small(r.read_ue()?, 15, "a sequence parameter set ID past 15")?;
    let mut s = blank(
        sps_video_parameter_set_id,
        sub_layers,
        profile_tier_level,
        id,
    );
    s.sps_temporal_id_nesting = sps_temporal_id_nesting;
    picture_format(&mut r, &mut s, ranges)?;
    s.sps_sub_layer_ordering_info_present = r.read_bit()?;
    s.sub_layer_ordering = ordering(
        &mut r,
        s.sps_sub_layer_ordering_info_present,
        sub_layers,
        ranges,
    )?;
    block_sizes(&mut r, &mut s, ranges)?;
    s.scaling_list_enabled = r.read_bit()?;
    if s.scaling_list_enabled && r.read_bit()? {
        s.scaling_list_data = Some(scaling::read(&mut r)?);
    }
    s.amp_enabled = r.read_bit()?;
    s.sample_adaptive_offset_enabled = r.read_bit()?;
    if r.read_bit()? {
        s.pcm = Some(parts::pcm(&mut r, &s, ranges)?);
    }
    reference_sets(&mut r, &mut s, ranges)?;
    s.sps_temporal_mvp_enabled = r.read_bit()?;
    s.strong_intra_smoothing_enabled = r.read_bit()?;
    let width = u64::from(s.pic_width_in_luma_samples) >> s.min_cb_log2_size().min(63);
    let height = u64::from(s.pic_height_in_luma_samples) >> s.min_cb_log2_size().min(63);
    if ranges == Ranges::Checked {
        limits.elements(width.saturating_mul(height), 0)?;
    }
    let present = r.position();
    if r.read_bit()? {
        s.vui = Some(usability::read(&mut r, sub_layers, ranges)?);
    }
    match (extensions(&mut r, &mut s), ranges) {
        (Err(_), Ranges::Unchecked) => Ok((s, present)),
        (result, _) => result.map(|()| (s, present)),
    }
}

/// A set with its first fields, the rest zero, empty or absent.
fn blank(vps_id: u8, sub_layers: u8, ptl: ProfileTierLevel, id: u8) -> Sps {
    Sps {
        sps_video_parameter_set_id: vps_id,
        sps_max_sub_layers_minus1: sub_layers,
        sps_temporal_id_nesting: false,
        profile_tier_level: ptl,
        sps_seq_parameter_set_id: id,
        chroma_format_idc: 0,
        separate_colour_plane: false,
        pic_width_in_luma_samples: 0,
        pic_height_in_luma_samples: 0,
        conformance_window: None,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
        log2_max_pic_order_cnt_lsb_minus4: 0,
        sps_sub_layer_ordering_info_present: false,
        sub_layer_ordering: Vec::new(),
        log2_min_luma_coding_block_size_minus3: 0,
        log2_diff_max_min_luma_coding_block_size: 0,
        log2_min_luma_transform_block_size_minus2: 0,
        log2_diff_max_min_luma_transform_block_size: 0,
        max_transform_hierarchy_depth_inter: 0,
        max_transform_hierarchy_depth_intra: 0,
        scaling_list_enabled: false,
        scaling_list_data: None,
        amp_enabled: false,
        sample_adaptive_offset_enabled: false,
        pcm: None,
        short_term_ref_pic_sets: Vec::new(),
        long_term_ref_pics: None,
        sps_temporal_mvp_enabled: false,
        strong_intra_smoothing_enabled: false,
        vui: None,
        range_extension: None,
        multilayer_extension: None,
    }
}

/// From `chroma_format_idc` to `log2_max_pic_order_cnt_lsb_minus4`.
fn picture_format(r: &mut BitReader<'_>, s: &mut Sps, ranges: Ranges) -> Result<(), Error> {
    s.chroma_format_idc = ranges.small(r.read_ue()?, 3, "a chroma format past 4:4:4")?;
    if s.chroma_format_idc == 3 {
        s.separate_colour_plane = r.read_bit()?;
    }
    s.pic_width_in_luma_samples = small(r.read_ue()?)?;
    s.pic_height_in_luma_samples = small(r.read_ue()?)?;
    if r.read_bit()? {
        let mut window = [0; 4];
        for side in &mut window {
            *side = small(r.read_ue()?)?;
        }
        s.conformance_window = Some(window);
    }
    let window = s.conformance_window.unwrap_or([0; 4]).map(u64::from);
    let (width, height) = (s.pic_width_in_luma_samples, s.pic_height_in_luma_samples);
    let chroma = u32::from(s.chroma_array_type());
    super::conformance(width, height, chroma, window)?;
    s.bit_depth_luma_minus8 = ranges.small(r.read_ue()?, 8, "a bit depth past 16")?;
    s.bit_depth_chroma_minus8 = ranges.small(r.read_ue()?, 8, "a bit depth past 16")?;
    let lsb = r.read_ue()?;
    s.log2_max_pic_order_cnt_lsb_minus4 =
        ranges.small(lsb, 12, "a picture order count past 16 bits")?;
    Ok(())
}

/// The coding and transform block sizes and depths, checked against each other and against
/// the picture's size.
fn block_sizes(r: &mut BitReader<'_>, s: &mut Sps, ranges: Ranges) -> Result<(), Error> {
    let mut size = || -> Result<u8, Error> { ranges.small(r.read_ue()?, 6, BLOCKS) };
    s.log2_min_luma_coding_block_size_minus3 = size()?;
    s.log2_diff_max_min_luma_coding_block_size = size()?;
    s.log2_min_luma_transform_block_size_minus2 = size()?;
    s.log2_diff_max_min_luma_transform_block_size = size()?;
    let (ctb, min_tb) = (s.ctb_log2_size(), s.min_tb_log2_size());
    ranges.check(
        (4..=6).contains(&ctb),
        "coding tree blocks other than 16 to 64 wide",
    )?;
    ranges.check(min_tb < s.min_cb_log2_size(), BLOCKS)?;
    ranges.check(s.max_tb_log2_size() <= ctb.min(5), BLOCKS)?;
    let depth = u8::try_from(ctb.saturating_sub(min_tb)).unwrap_or(0);
    s.max_transform_hierarchy_depth_inter = ranges.small(r.read_ue()?, depth, BLOCKS)?;
    s.max_transform_hierarchy_depth_intra = ranges.small(r.read_ue()?, depth, BLOCKS)?;
    let min_cb = 1u32 << s.min_cb_log2_size().min(31);
    let (width, height) = (s.pic_width_in_luma_samples, s.pic_height_in_luma_samples);
    ranges.check(
        width > 0 && height > 0 && width % min_cb == 0 && height % min_cb == 0,
        "a picture size that isn't a whole number of coding blocks",
    )?;
    Ok(())
}

const BLOCKS: &str = "coding or transform block sizes out of range";

/// The short-term sets and long-term pictures.
fn reference_sets(r: &mut BitReader<'_>, s: &mut Sps, ranges: Ranges) -> Result<(), Error> {
    let count = r.read_ue()?;
    if count > 64 {
        return Err(invalid("more than 64 short-term reference picture sets"));
    }
    let max_pics = match ranges {
        Ranges::Checked => s.highest_ordering().max_dec_pic_buffering_minus1,
        Ranges::Unchecked => 16,
    };
    for idx in 0..usize::try_from(count).unwrap_or(0) {
        let set = rps::read(r, idx, &s.short_term_ref_pic_sets, false, max_pics)?;
        s.short_term_ref_pic_sets.push(set);
    }
    if r.read_bit()? {
        let count = r.read_ue()?;
        if count > 32 {
            return Err(invalid("more than 32 long-term reference pictures"));
        }
        let bits = u32::from(s.log2_max_pic_order_cnt_lsb_minus4.min(12)) + 4;
        let mut pics = Vec::new();
        for _ in 0..count {
            pics.push(LongTermRefPicSps {
                lt_ref_pic_poc_lsb_sps: u16::try_from(r.read_bits(bits)?).unwrap_or(0),
                used_by_curr_pic_lt_sps: r.read_bit()?,
            });
        }
        s.long_term_ref_pics = Some(pics);
    }
    Ok(())
}

/// The extension flags and the extensions after the VUI; any later extension data is passed
/// over.
fn extensions(r: &mut BitReader<'_>, s: &mut Sps) -> Result<(), Error> {
    if !r.read_bit()? {
        return Ok(());
    }
    let range = r.read_bit()?;
    let multilayer = r.read_bit()?;
    if r.read_bit()? || r.read_bit()? {
        return Err(invalid(
            "a 3D or screen content coding sequence parameter set",
        ));
    }
    r.skip_bits(4)?; // sps_extension_4bits: any data they flag is to be ignored
    if range {
        s.range_extension = Some(parts::range_extension(r)?);
    }
    if multilayer {
        s.multilayer_extension = Some(r.read_bit()?);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
