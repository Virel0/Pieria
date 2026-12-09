//! AV1 sequence header OBUs in full (AV1 specification 5.5 and 6.4).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::bits::{Ranges, f8, f16, f32, uvlc};

/// `SELECT_SCREEN_CONTENT_TOOLS` and `SELECT_INTEGER_MV`: the frame header says.
pub const SELECT: u8 = 2;

/// Every field of a sequence header OBU. Fields keep the syntax elements' names and values (a
/// `_minus_1` field holds what the bitstream does), as Vulkan Video's
/// `StdVideoAV1SequenceHeader` takes them; those a reduced still picture header leaves out hold
/// the values 5.5.1 gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceHeader {
    /// `seq_profile`: 0 Main, 1 High, 2 Professional.
    pub seq_profile: u8,
    /// `still_picture`: the coded video sequence is one frame.
    pub still_picture: bool,
    /// `reduced_still_picture_header`.
    pub reduced_still_picture_header: bool,
    /// `timing_info( )`, if `timing_info_present_flag` is set.
    pub timing_info: Option<TimingInfo>,
    /// `decoder_model_info( )`, if `decoder_model_info_present_flag` is set.
    pub decoder_model_info: Option<DecoderModelInfo>,
    /// `initial_display_delay_present_flag`.
    pub initial_display_delay_present: bool,
    /// The operating points, 1 to 32, the decoder's choice first.
    pub operating_points: Vec<OperatingPoint>,
    /// `frame_width_bits_minus_1`.
    pub frame_width_bits_minus_1: u8,
    /// `frame_height_bits_minus_1`.
    pub frame_height_bits_minus_1: u8,
    /// `max_frame_width_minus_1`.
    pub max_frame_width_minus_1: u16,
    /// `max_frame_height_minus_1`.
    pub max_frame_height_minus_1: u16,
    /// `frame_id_numbers_present_flag`.
    pub frame_id_numbers_present: bool,
    /// `delta_frame_id_length_minus_2`, 0 without frame IDs.
    pub delta_frame_id_length_minus_2: u8,
    /// `additional_frame_id_length_minus_1`, 0 without frame IDs.
    pub additional_frame_id_length_minus_1: u8,
    /// `use_128x128_superblock`.
    pub use_128x128_superblock: bool,
    /// `enable_filter_intra`.
    pub enable_filter_intra: bool,
    /// `enable_intra_edge_filter`.
    pub enable_intra_edge_filter: bool,
    /// `enable_interintra_compound`.
    pub enable_interintra_compound: bool,
    /// `enable_masked_compound`.
    pub enable_masked_compound: bool,
    /// `enable_warped_motion`.
    pub enable_warped_motion: bool,
    /// `enable_dual_filter`.
    pub enable_dual_filter: bool,
    /// `enable_order_hint`.
    pub enable_order_hint: bool,
    /// `enable_jnt_comp`.
    pub enable_jnt_comp: bool,
    /// `enable_ref_frame_mvs`.
    pub enable_ref_frame_mvs: bool,
    /// `seq_choose_screen_content_tools`.
    pub seq_choose_screen_content_tools: bool,
    /// `seq_force_screen_content_tools`: 0, 1, or [`SELECT`] for the frame header to say.
    pub seq_force_screen_content_tools: u8,
    /// `seq_choose_integer_mv`.
    pub seq_choose_integer_mv: bool,
    /// `seq_force_integer_mv`: 0, 1, or [`SELECT`] for the frame header to say.
    pub seq_force_integer_mv: u8,
    /// `order_hint_bits_minus_1`, 0 without order hints.
    pub order_hint_bits_minus_1: u8,
    /// `enable_superres`.
    pub enable_superres: bool,
    /// `enable_cdef`.
    pub enable_cdef: bool,
    /// `enable_restoration`.
    pub enable_restoration: bool,
    /// `color_config( )`.
    pub color_config: ColorConfig,
    /// `film_grain_params_present`.
    pub film_grain_params_present: bool,
}

/// `timing_info( )` (5.5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingInfo {
    /// `num_units_in_display_tick`, above 0.
    pub num_units_in_display_tick: u32,
    /// `time_scale`, above 0.
    pub time_scale: u32,
    /// `equal_picture_interval`.
    pub equal_picture_interval: bool,
    /// `num_ticks_per_picture_minus_1`, up to 2^32 - 2; 0 without an equal interval.
    pub num_ticks_per_picture_minus_1: u32,
}

/// `decoder_model_info( )` (5.5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecoderModelInfo {
    /// `buffer_delay_length_minus_1`.
    pub buffer_delay_length_minus_1: u8,
    /// `num_units_in_decoding_tick`, above 0.
    pub num_units_in_decoding_tick: u32,
    /// `buffer_removal_time_length_minus_1`.
    pub buffer_removal_time_length_minus_1: u8,
    /// `frame_presentation_time_length_minus_1`.
    pub frame_presentation_time_length_minus_1: u8,
}

/// One operating point: which layers it decodes and the level it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatingPoint {
    /// `operating_point_idc`: bit k for temporal layer k, bit 8 + j for spatial layer j; 0 for
    /// a stream without layers.
    pub operating_point_idc: u16,
    /// `seq_level_idx`: 0 is level 2.0, 8 is 4.0, 31 no level.
    pub seq_level_idx: u8,
    /// `seq_tier`: 0 Main, 1 High.
    pub seq_tier: u8,
    /// `operating_parameters_info( )`, if `decoder_model_present_for_this_op` is set.
    pub operating_parameters_info: Option<OperatingParameters>,
    /// `initial_display_delay_minus_1`, if `initial_display_delay_present_for_this_op` is set.
    pub initial_display_delay_minus_1: Option<u8>,
}

/// `operating_parameters_info( )` (5.5.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatingParameters {
    /// `decoder_buffer_delay`, in 1/90000 seconds.
    pub decoder_buffer_delay: u32,
    /// `encoder_buffer_delay`, in 1/90000 seconds.
    pub encoder_buffer_delay: u32,
    /// `low_delay_mode_flag`.
    pub low_delay_mode: bool,
}

/// `color_config( )` (5.5.2), with the values it infers filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorConfig {
    /// `high_bitdepth`.
    pub high_bitdepth: bool,
    /// `twelve_bit`, only ever set in the Professional profile.
    pub twelve_bit: bool,
    /// `mono_chrome`.
    pub mono_chrome: bool,
    /// `color_description_present_flag`.
    pub color_description_present: bool,
    /// `color_primaries` (H.273): 1 BT.709, 9 BT.2020; 2 unspecified.
    pub color_primaries: u8,
    /// `transfer_characteristics` (H.273): 1 BT.709, 16 PQ, 18 HLG; 2 unspecified.
    pub transfer_characteristics: u8,
    /// `matrix_coefficients` (H.273): 0 identity, 1 BT.709, 9 BT.2020; 2 unspecified.
    pub matrix_coefficients: u8,
    /// `color_range`: full swing rather than studio swing.
    pub color_range: bool,
    /// `subsampling_x`.
    pub subsampling_x: bool,
    /// `subsampling_y`.
    pub subsampling_y: bool,
    /// `chroma_sample_position`: 0 unknown, 1 vertical, 2 colocated.
    pub chroma_sample_position: u8,
    /// `separate_uv_delta_q`.
    pub separate_uv_delta_q: bool,
}

impl ColorConfig {
    /// `BitDepth`: 8, 10 or 12.
    pub fn bit_depth(&self) -> u8 {
        match (self.high_bitdepth, self.twelve_bit) {
            (_, true) => 12,
            (true, false) => 10,
            (false, false) => 8,
        }
    }

    /// `NumPlanes`: 1 or 3.
    pub fn num_planes(&self) -> u8 {
        if self.mono_chrome { 1 } else { 3 }
    }
}

impl SequenceHeader {
    /// `OrderHintBits`: 0 without order hints, else 1 to 8.
    pub fn order_hint_bits(&self) -> u32 {
        if self.enable_order_hint {
            u32::from(self.order_hint_bits_minus_1) + 1
        } else {
            0
        }
    }

    /// `idLen`, the bits of a frame ID, 0 without frame IDs.
    pub fn frame_id_bits(&self) -> u32 {
        if self.frame_id_numbers_present {
            u32::from(self.additional_frame_id_length_minus_1)
                + u32::from(self.delta_frame_id_length_minus_2)
                + 3
        } else {
            0
        }
    }

    /// Whether the frame header carries `temporal_point_info( )` for shown frames: a decoder
    /// model without an equal picture interval.
    pub fn frame_presentation_times(&self) -> bool {
        self.decoder_model_info.is_some()
            && !self.timing_info.is_some_and(|t| t.equal_picture_interval)
    }
}

/// Reads a sequence header OBU's payload, `ranges` saying whether values outside the ranges
/// 6.4 gives them are refused.
pub(super) fn read(payload: &[u8], ranges: Ranges) -> Result<SequenceHeader, Error> {
    let mut r = BitReader::new(payload);
    let seq_profile = f8(&mut r, 3)?;
    if seq_profile > 2 {
        return Err(Error::Unsupported {
            at: 0,
            what: "an AV1 profile the specification reserves",
        });
    }
    let still_picture = r.read_bit()?;
    let reduced = r.read_bit()?;
    ranges.check(
        still_picture || !reduced,
        "a reduced still picture header for more than one picture",
    )?;
    let mut s = blank(seq_profile, still_picture, reduced);
    if reduced {
        s.operating_points.push(OperatingPoint {
            operating_point_idc: 0,
            seq_level_idx: f8(&mut r, 5)?,
            seq_tier: 0,
            operating_parameters_info: None,
            initial_display_delay_minus_1: None,
        });
    } else {
        timing_and_points(&mut r, &mut s, ranges)?;
    }
    frame_sizes(&mut r, &mut s)?;
    tools(&mut r, &mut s)?;
    s.color_config = color_config(&mut r, seq_profile, ranges)?;
    s.film_grain_params_present = r.read_bit()?;
    Ok(s)
}

/// A header with its first fields, the rest as a reduced still picture header infers them.
pub(super) fn blank(seq_profile: u8, still_picture: bool, reduced: bool) -> SequenceHeader {
    SequenceHeader {
        seq_profile,
        still_picture,
        reduced_still_picture_header: reduced,
        timing_info: None,
        decoder_model_info: None,
        initial_display_delay_present: false,
        operating_points: Vec::new(),
        frame_width_bits_minus_1: 0,
        frame_height_bits_minus_1: 0,
        max_frame_width_minus_1: 0,
        max_frame_height_minus_1: 0,
        frame_id_numbers_present: false,
        delta_frame_id_length_minus_2: 0,
        additional_frame_id_length_minus_1: 0,
        use_128x128_superblock: false,
        enable_filter_intra: false,
        enable_intra_edge_filter: false,
        enable_interintra_compound: false,
        enable_masked_compound: false,
        enable_warped_motion: false,
        enable_dual_filter: false,
        enable_order_hint: false,
        enable_jnt_comp: false,
        enable_ref_frame_mvs: false,
        seq_choose_screen_content_tools: true,
        seq_force_screen_content_tools: SELECT,
        seq_choose_integer_mv: true,
        seq_force_integer_mv: SELECT,
        order_hint_bits_minus_1: 0,
        enable_superres: false,
        enable_cdef: false,
        enable_restoration: false,
        color_config: ColorConfig {
            high_bitdepth: false,
            twelve_bit: false,
            mono_chrome: false,
            color_description_present: false,
            color_primaries: 2,
            transfer_characteristics: 2,
            matrix_coefficients: 2,
            color_range: false,
            subsampling_x: true,
            subsampling_y: true,
            chroma_sample_position: 0,
            separate_uv_delta_q: false,
        },
        film_grain_params_present: false,
    }
}

/// From `timing_info_present_flag` to the last operating point.
fn timing_and_points(
    r: &mut BitReader<'_>,
    s: &mut SequenceHeader,
    ranges: Ranges,
) -> Result<(), Error> {
    if r.read_bit()? {
        s.timing_info = Some(timing_info(r, ranges)?);
        if r.read_bit()? {
            let d = DecoderModelInfo {
                buffer_delay_length_minus_1: f8(r, 5)?,
                num_units_in_decoding_tick: f32(r, 32)?,
                buffer_removal_time_length_minus_1: f8(r, 5)?,
                frame_presentation_time_length_minus_1: f8(r, 5)?,
            };
            ranges.check(d.num_units_in_decoding_tick > 0, "a decoding tick of zero")?;
            s.decoder_model_info = Some(d);
        }
    }
    s.initial_display_delay_present = r.read_bit()?;
    let count = f8(r, 5)?.saturating_add(1);
    for _ in 0..count {
        let p = operating_point(r, s)?;
        ranges.check(
            s.operating_points
                .iter()
                .all(|q| q.operating_point_idc != p.operating_point_idc),
            "two operating points with the same layers",
        )?;
        ranges.check(
            p.seq_level_idx <= 23 || p.seq_level_idx == 31,
            "a level the specification reserves",
        )?;
        s.operating_points.push(p);
    }
    Ok(())
}

/// Reads `timing_info( )` (5.5.3).
fn timing_info(r: &mut BitReader<'_>, ranges: Ranges) -> Result<TimingInfo, Error> {
    let mut t = TimingInfo {
        num_units_in_display_tick: f32(r, 32)?,
        time_scale: f32(r, 32)?,
        equal_picture_interval: r.read_bit()?,
        num_ticks_per_picture_minus_1: 0,
    };
    ranges.check(
        t.num_units_in_display_tick > 0 && t.time_scale > 0,
        "a timing of zero ticks",
    )?;
    if t.equal_picture_interval {
        t.num_ticks_per_picture_minus_1 = uvlc(r)?;
        ranges.check(
            t.num_ticks_per_picture_minus_1 < u32::MAX,
            "num_ticks_per_picture_minus_1 past 2^32 - 2",
        )?;
    }
    Ok(t)
}

/// One operating point's fields.
fn operating_point(r: &mut BitReader<'_>, s: &SequenceHeader) -> Result<OperatingPoint, Error> {
    let operating_point_idc = f16(r, 12)?;
    let seq_level_idx = f8(r, 5)?;
    let seq_tier = if seq_level_idx > 7 { f8(r, 1)? } else { 0 };
    let mut operating_parameters_info = None;
    if let Some(d) = s.decoder_model_info
        && r.read_bit()?
    {
        let n = u32::from(d.buffer_delay_length_minus_1) + 1;
        operating_parameters_info = Some(OperatingParameters {
            decoder_buffer_delay: f32(r, n)?,
            encoder_buffer_delay: f32(r, n)?,
            low_delay_mode: r.read_bit()?,
        });
    }
    let initial_display_delay_minus_1 = if s.initial_display_delay_present && r.read_bit()? {
        Some(f8(r, 4)?)
    } else {
        None
    };
    Ok(OperatingPoint {
        operating_point_idc,
        seq_level_idx,
        seq_tier,
        operating_parameters_info,
        initial_display_delay_minus_1,
    })
}

/// From `frame_width_bits_minus_1` to the frame ID lengths.
fn frame_sizes(r: &mut BitReader<'_>, s: &mut SequenceHeader) -> Result<(), Error> {
    s.frame_width_bits_minus_1 = f8(r, 4)?;
    s.frame_height_bits_minus_1 = f8(r, 4)?;
    s.max_frame_width_minus_1 = f16(r, u32::from(s.frame_width_bits_minus_1) + 1)?;
    s.max_frame_height_minus_1 = f16(r, u32::from(s.frame_height_bits_minus_1) + 1)?;
    if !s.reduced_still_picture_header {
        s.frame_id_numbers_present = r.read_bit()?;
    }
    if s.frame_id_numbers_present {
        s.delta_frame_id_length_minus_2 = f8(r, 4)?;
        s.additional_frame_id_length_minus_1 = f8(r, 3)?;
    }
    Ok(())
}

/// From `use_128x128_superblock` to `enable_restoration`.
fn tools(r: &mut BitReader<'_>, s: &mut SequenceHeader) -> Result<(), Error> {
    s.use_128x128_superblock = r.read_bit()?;
    s.enable_filter_intra = r.read_bit()?;
    s.enable_intra_edge_filter = r.read_bit()?;
    if !s.reduced_still_picture_header {
        s.enable_interintra_compound = r.read_bit()?;
        s.enable_masked_compound = r.read_bit()?;
        s.enable_warped_motion = r.read_bit()?;
        s.enable_dual_filter = r.read_bit()?;
        s.enable_order_hint = r.read_bit()?;
        if s.enable_order_hint {
            s.enable_jnt_comp = r.read_bit()?;
            s.enable_ref_frame_mvs = r.read_bit()?;
        }
        s.seq_choose_screen_content_tools = r.read_bit()?;
        if !s.seq_choose_screen_content_tools {
            s.seq_force_screen_content_tools = f8(r, 1)?;
        }
        if s.seq_force_screen_content_tools > 0 {
            s.seq_choose_integer_mv = r.read_bit()?;
            if !s.seq_choose_integer_mv {
                s.seq_force_integer_mv = f8(r, 1)?;
            }
        }
        if s.enable_order_hint {
            s.order_hint_bits_minus_1 = f8(r, 3)?;
        }
    }
    s.enable_superres = r.read_bit()?;
    s.enable_cdef = r.read_bit()?;
    s.enable_restoration = r.read_bit()?;
    Ok(())
}

/// Reads `color_config( )` (5.5.2).
fn color_config(r: &mut BitReader<'_>, profile: u8, ranges: Ranges) -> Result<ColorConfig, Error> {
    let mut c = blank(profile, false, false).color_config;
    c.high_bitdepth = r.read_bit()?;
    c.twelve_bit = profile == 2 && c.high_bitdepth && r.read_bit()?;
    c.mono_chrome = profile != 1 && r.read_bit()?;
    c.color_description_present = r.read_bit()?;
    if c.color_description_present {
        c.color_primaries = f8(r, 8)?;
        c.transfer_characteristics = f8(r, 8)?;
        c.matrix_coefficients = f8(r, 8)?;
    }
    if c.mono_chrome {
        c.color_range = r.read_bit()?;
        return Ok(c);
    }
    // BT.709 primaries, sRGB transfer and the identity matrix: full-range 4:4:4.
    if (
        c.color_primaries,
        c.transfer_characteristics,
        c.matrix_coefficients,
    ) == (1, 13, 0)
    {
        c.color_range = true;
        (c.subsampling_x, c.subsampling_y) = (false, false);
    } else {
        c.color_range = r.read_bit()?;
        (c.subsampling_x, c.subsampling_y) = match (profile, c.bit_depth()) {
            (0, _) => (true, true),
            (1, _) => (false, false),
            (_, 12) => {
                let x = r.read_bit()?;
                (x, x && r.read_bit()?)
            }
            _ => (true, false),
        };
        if c.subsampling_x && c.subsampling_y {
            c.chroma_sample_position = f8(r, 2)?;
        }
    }
    ranges.check(
        c.matrix_coefficients != 0 || !(c.subsampling_x || c.subsampling_y),
        "the identity matrix with subsampled chroma",
    )?;
    c.separate_uv_delta_q = r.read_bit()?;
    Ok(c)
}
