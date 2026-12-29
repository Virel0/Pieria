//! H.264 sequence parameter sets in full, as a decoder needs them (ITU-T H.264, 7.3.2.1.1 and
//! 7.4.2.1.1).

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::scaling::{self, ScalingLists, ScalingMatrix};
use super::usability::{self, Vui};
use crate::nal::rbsp;
use crate::{SignalPlace, byte, invalid, small};

/// The NAL unit type of a sequence parameter set.
const SPS: u8 = 7;

/// The profiles whose sequence parameter sets carry chroma format and bit depth (7.3.2.1.1).
const HIGH_PROFILES: [u8; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

/// Every field of an H.264 sequence parameter set. Fields keep the syntax elements' names and
/// values (a `_minus1` field holds what the bitstream does), as the APIs that take them to a
/// GPU do; the methods give the values derived from them. Each value was checked against the
/// range 7.4.2.1.1 gives it where a decoder relies on that range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    /// `profile_idc`: 66 Baseline, 77 Main, 100 High…
    pub profile_idc: u8,
    /// `constraint_set0_flag` to `constraint_set5_flag`, the first in the top bit; the two
    /// reserved bits below them are cleared.
    pub constraint_flags: u8,
    /// `level_idc`, the level times ten.
    pub level_idc: u8,
    /// `seq_parameter_set_id`, 0 to 31.
    pub seq_parameter_set_id: u8,
    /// `chroma_format_idc`: 0 monochrome, 1 4:2:0, 2 4:2:2, 3 4:4:4. 1 for the profiles that
    /// don't send it.
    pub chroma_format_idc: u8,
    /// `separate_colour_plane_flag`: 4:4:4 coded as three monochrome planes.
    pub separate_colour_plane: bool,
    /// `bit_depth_luma_minus8`, 0 to 6.
    pub bit_depth_luma_minus8: u8,
    /// `bit_depth_chroma_minus8`, 0 to 6.
    pub bit_depth_chroma_minus8: u8,
    /// `qpprime_y_zero_transform_bypass_flag`: lossless coding at QP′Y 0.
    pub qpprime_y_zero_transform_bypass: bool,
    /// The scaling matrix, if `seq_scaling_matrix_present_flag` is set; flat lists if not.
    pub scaling: Option<ScalingMatrix>,
    /// `log2_max_frame_num_minus4`, 0 to 12.
    pub log2_max_frame_num_minus4: u8,
    /// How picture order counts are coded, with that type's fields.
    pub pic_order_cnt: PicOrderCntType,
    /// `max_num_ref_frames`, 0 to 16.
    pub max_num_ref_frames: u8,
    /// `gaps_in_frame_num_value_allowed_flag`.
    pub gaps_in_frame_num_allowed: bool,
    /// `pic_width_in_mbs_minus1`.
    pub pic_width_in_mbs_minus1: u32,
    /// `pic_height_in_map_units_minus1`: map units are macroblocks in frames-only streams and
    /// pairs of them otherwise.
    pub pic_height_in_map_units_minus1: u32,
    /// `frame_mbs_only_flag`: every picture is a frame, coded as frame macroblocks.
    pub frame_mbs_only: bool,
    /// `mb_adaptive_frame_field_flag`: frames may switch macroblock pairs between frame and
    /// field coding (MBAFF).
    pub mb_adaptive_frame_field: bool,
    /// `direct_8x8_inference_flag`.
    pub direct_8x8_inference: bool,
    /// `frame_crop_left_offset`, `_right_`, `_top_` and `_bottom_`, if `frame_cropping_flag` is
    /// set, in crop units (see [`Sps::cropped_size`]).
    pub crop: Option<[u32; 4]>,
    /// The video usability information, if `vui_parameters_present_flag` is set.
    pub vui: Option<Vui>,
}

/// `pic_order_cnt_type` and the fields each type has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PicOrderCntType {
    /// Type 0: slices send the count's low bits.
    Lsb {
        /// `log2_max_pic_order_cnt_lsb_minus4`, 0 to 12.
        log2_max_pic_order_cnt_lsb_minus4: u8,
    },
    /// Type 1: counts follow a cycle of expected offsets from the frame number.
    Cycle {
        /// `delta_pic_order_always_zero_flag`.
        delta_pic_order_always_zero: bool,
        /// `offset_for_non_ref_pic`.
        offset_for_non_ref_pic: i32,
        /// `offset_for_top_to_bottom_field`.
        offset_for_top_to_bottom_field: i32,
        /// `offset_for_ref_frame`, one per frame of the cycle: up to 255.
        offset_for_ref_frame: Vec<i32>,
    },
    /// Type 2: counts follow decoding order, from the frame number.
    FrameNum,
}

impl PicOrderCntType {
    /// The `pic_order_cnt_type` syntax element.
    pub fn idc(&self) -> u8 {
        match self {
            Self::Lsb { .. } => 0,
            Self::Cycle { .. } => 1,
            Self::FrameNum => 2,
        }
    }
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

    /// `MaxFrameNum`, the modulus of `frame_num`.
    pub fn max_frame_num(&self) -> u32 {
        1 << (u32::from(self.log2_max_frame_num_minus4) + 4)
    }

    /// `PicWidthInMbs`.
    pub fn width_in_mbs(&self) -> u32 {
        self.pic_width_in_mbs_minus1.saturating_add(1)
    }

    /// `FrameHeightInMbs`: twice the map units in a stream that may code fields.
    pub fn frame_height_in_mbs(&self) -> u32 {
        let units = self.pic_height_in_map_units_minus1.saturating_add(1);
        if self.frame_mbs_only {
            units
        } else {
            units.saturating_mul(2)
        }
    }

    /// `PicSizeInMapUnits`, at most [`Limits::max_elements`] as parsing checked.
    pub fn pic_size_in_map_units(&self) -> u32 {
        let units = self.pic_height_in_map_units_minus1.saturating_add(1);
        self.width_in_mbs().saturating_mul(units)
    }

    /// The width and height of the pictures output, after cropping (7-19 to 7-24).
    pub fn cropped_size(&self) -> (u32, u32) {
        let height_units = self.pic_height_in_map_units_minus1.saturating_add(1);
        let crop = self.crop.unwrap_or([0; 4]).map(u64::from);
        let (width_mbs, chroma) = (self.width_in_mbs(), u32::from(self.chroma_array_type()));
        // Parsing checked the crop leaves a picture.
        super::size(width_mbs, height_units, self.frame_mbs_only, chroma, crop).unwrap_or((0, 0))
    }

    /// The scaling lists pictures use when their picture parameter set sends none.
    pub fn scaling_lists(&self) -> ScalingLists {
        self.scaling.map_or(ScalingLists::FLAT, |m| m.lists)
    }
}

/// Whether values are checked against the ranges H.264 gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ranges {
    /// Refused outside them, for decoding.
    Checked,
    /// Kept as far as the fields hold them, for a probe reporting what it can: a value too
    /// large for its field is held at the field's largest, a picture order count type past 2
    /// reads as type 2, and the picture's size isn't held within the limits. Such a set is
    /// never handed to a decoder.
    Unchecked,
}

impl Ranges {
    /// An unsigned value of at most `max`, which is below 256.
    fn small(self, value: u64, max: u8, what: &'static str) -> Result<u8, Error> {
        match self {
            Self::Checked => ranged(value, max, what),
            Self::Unchecked => Ok(u8::try_from(value).unwrap_or(u8::MAX)),
        }
    }

    /// A signed 32-bit value.
    fn signed(self, value: i64) -> Result<i32, Error> {
        match self {
            Self::Checked => signed(value),
            Self::Unchecked => Ok(i32::try_from(
                value.clamp(-i64::from(i32::MAX), i64::from(i32::MAX)),
            )
            .unwrap_or(0)),
        }
    }
}

/// Reads the sequence parameter set in `nal`, a whole NAL unit with its one-byte header,
/// checking each value a decoder relies on and holding the picture order count cycle and the
/// picture's macroblocks within `limits`.
pub fn parse_sequence(nal: &[u8], limits: &Limits) -> Result<Sps, Error> {
    read(nal, limits, Ranges::Checked)
}

/// Reads the sequence parameter set in `nal`, its values checked or not as `ranges` says.
pub(crate) fn read(nal: &[u8], limits: &Limits, ranges: Ranges) -> Result<Sps, Error> {
    placed(nal, limits, ranges).map(|(s, _)| s)
}

/// Where the sequence parameter set in `nal`, a whole NAL unit with its one-byte header, says what
/// its samples stand for.
pub fn signal_place(nal: &[u8], limits: &Limits) -> Result<SignalPlace, Error> {
    let (_, present) = placed(nal, limits, Ranges::Checked)?;
    SignalPlace::of(&rbsp(nal.get(1..).unwrap_or_default()), present)
}

/// [`read`], with the place of `vui_parameters_present_flag`, in bits after the header.
fn placed(nal: &[u8], limits: &Limits, ranges: Ranges) -> Result<(Sps, u64), Error> {
    let (&header, payload) = nal.split_first().ok_or(Error::Truncated { at: 0 })?;
    if header & 0x1F != SPS {
        return Err(invalid("a NAL unit that isn't a sequence parameter set"));
    }
    let data = rbsp(payload);
    let mut r = BitReader::new(&data);
    let profile_idc = byte(&mut r)?;
    let constraint_flags = byte(&mut r)? >> 2 << 2;
    let level_idc = byte(&mut r)?;
    let seq_parameter_set_id = ranges.small(r.read_ue()?, 31, "a parameter set ID past 31")?;
    let mut s = Sps {
        profile_idc,
        constraint_flags,
        level_idc,
        seq_parameter_set_id,
        chroma_format_idc: 1,
        separate_colour_plane: false,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
        qpprime_y_zero_transform_bypass: false,
        scaling: None,
        log2_max_frame_num_minus4: 0,
        pic_order_cnt: PicOrderCntType::FrameNum,
        max_num_ref_frames: 0,
        gaps_in_frame_num_allowed: false,
        pic_width_in_mbs_minus1: 0,
        pic_height_in_map_units_minus1: 0,
        frame_mbs_only: true,
        mb_adaptive_frame_field: false,
        direct_8x8_inference: false,
        crop: None,
        vui: None,
    };
    if HIGH_PROFILES.contains(&profile_idc) {
        chroma_and_depth(&mut r, &mut s, ranges)?;
    }
    let frame_num = r.read_ue()?;
    s.log2_max_frame_num_minus4 = ranges.small(frame_num, 12, "a frame number past 16 bits")?;
    s.pic_order_cnt = pic_order_cnt(&mut r, limits, ranges)?;
    s.max_num_ref_frames = ranges.small(r.read_ue()?, 16, "more than 16 reference frames")?;
    s.gaps_in_frame_num_allowed = r.read_bit()?;
    s.pic_width_in_mbs_minus1 = small(r.read_ue()?)?;
    s.pic_height_in_map_units_minus1 = small(r.read_ue()?)?;
    s.frame_mbs_only = r.read_bit()?;
    if !s.frame_mbs_only {
        s.mb_adaptive_frame_field = r.read_bit()?;
    }
    s.direct_8x8_inference = r.read_bit()?;
    if r.read_bit()? {
        let mut crop = [0; 4];
        for side in &mut crop {
            *side = small(r.read_ue()?)?;
        }
        s.crop = Some(crop);
    }
    let width = u64::from(s.width_in_mbs());
    let macroblocks = width.saturating_mul(u64::from(s.frame_height_in_mbs()));
    if ranges == Ranges::Checked {
        limits.elements(macroblocks, 0)?;
    }
    let crop = s.crop.unwrap_or([0; 4]).map(u64::from);
    let height_units = s.pic_height_in_map_units_minus1.saturating_add(1);
    let chroma = u32::from(s.chroma_array_type());
    super::size(
        s.width_in_mbs(),
        height_units,
        s.frame_mbs_only,
        chroma,
        crop,
    )?;
    let present = r.position();
    if r.read_bit()? {
        s.vui = Some(usability::read(&mut r)?);
    }
    Ok((s, present))
}

/// The high profiles' chroma format, bit depths, lossless flag and scaling matrix.
fn chroma_and_depth(r: &mut BitReader<'_>, s: &mut Sps, ranges: Ranges) -> Result<(), Error> {
    s.chroma_format_idc = ranges.small(r.read_ue()?, 3, "a chroma format past 4:4:4")?;
    if s.chroma_format_idc == 3 {
        s.separate_colour_plane = r.read_bit()?;
    }
    s.bit_depth_luma_minus8 = ranges.small(r.read_ue()?, 6, "a bit depth past 14")?;
    s.bit_depth_chroma_minus8 = ranges.small(r.read_ue()?, 6, "a bit depth past 14")?;
    s.qpprime_y_zero_transform_bypass = r.read_bit()?;
    if r.read_bit()? {
        let count = if s.chroma_format_idc == 3 { 12 } else { 8 };
        s.scaling = Some(scaling::read(r, count, None, ranges)?);
    }
    Ok(())
}

/// `pic_order_cnt_type` and its fields.
fn pic_order_cnt(
    r: &mut BitReader<'_>,
    limits: &Limits,
    ranges: Ranges,
) -> Result<PicOrderCntType, Error> {
    Ok(match r.read_ue()? {
        0 => PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4: ranges.small(
                r.read_ue()?,
                12,
                "a picture order count past 16 bits",
            )?,
        },
        1 => {
            let delta_pic_order_always_zero = r.read_bit()?;
            let offset_for_non_ref_pic = ranges.signed(r.read_se()?)?;
            let offset_for_top_to_bottom_field = ranges.signed(r.read_se()?)?;
            let cycle = r.read_ue()?;
            if cycle > 255 {
                return Err(invalid("a picture order cycle longer than 255"));
            }
            let mut offset_for_ref_frame = Vec::with_capacity(limits.elements(cycle, 0)?);
            for _ in 0..cycle {
                offset_for_ref_frame.push(ranges.signed(r.read_se()?)?);
            }
            PicOrderCntType::Cycle {
                delta_pic_order_always_zero,
                offset_for_non_ref_pic,
                offset_for_top_to_bottom_field,
                offset_for_ref_frame,
            }
        }
        2 => PicOrderCntType::FrameNum,
        _ if ranges == Ranges::Unchecked => PicOrderCntType::FrameNum,
        _ => return Err(invalid("a picture order count type past 2")),
    })
}

/// An unsigned value of at most `max`, which is below 256.
pub(crate) fn ranged(value: u64, max: u8, what: &'static str) -> Result<u8, Error> {
    u8::try_from(value)
        .ok()
        .filter(|&v| v <= max)
        .ok_or(invalid(what))
}

/// A signed 32-bit syntax element: the range −2^31 + 1 to 2^31 − 1 H.264 gives them all.
pub(crate) fn signed(value: i64) -> Result<i32, Error> {
    i32::try_from(value)
        .ok()
        .filter(|&v| v != i32::MIN)
        .ok_or(invalid("a signed value outside 32 bits"))
}

#[cfg(test)]
mod tests;
