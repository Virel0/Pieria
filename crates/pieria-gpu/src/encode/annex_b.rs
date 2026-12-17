//! The encoder's output as an Annex B byte stream (ITU-T H.264 and H.265, annex B): the
//! parameter sets the driver wrote, checked against what was asked, then each picture's NAL
//! units, each segment starting with the parameter sets again so it decodes on its own.

use std::io::Write;

use pieria_headers::h264::{H264Sps, parse_sps};
use pieria_headers::hevc;
use pieria_headers::nal::annex_b;

use pieria_core::Limits;

use super::h265::Tools;
use super::{Codec, EncodeError, Plan, Settings};

/// NAL unit types (table 7-1).
const NON_IDR_SLICE: u8 = 1;
const IDR_SLICE: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;

/// The sequence and picture parameter sets a driver wrote, as Annex B.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterSets {
    /// Both NAL units, each after its start code.
    pub bytes: Vec<u8>,
    /// What the sequence parameter set says.
    pub sps: H264Sps,
}

/// Checks the parameter sets a driver wrote: one sequence parameter set then one picture
/// parameter set, as Annex B, describing pictures of `settings`' size in High profile, 4:2:0
/// at 8 bits, as frames. A driver may change other fields, as Vulkan lets it; those are its
/// call.
pub fn parameter_sets(data: &[u8], settings: &Settings) -> Result<ParameterSets, EncodeError> {
    if !starts_with_start_code(data) {
        return Err(EncodeError::Output("parameter sets without a start code"));
    }
    let units = annex_b(data);
    let [sps, pps] = units.as_slice() else {
        return Err(EncodeError::Output("not one SPS and one PPS"));
    };
    if nal_type(sps) != Some(SPS) || nal_type(pps) != Some(PPS) {
        return Err(EncodeError::Output("not one SPS and one PPS"));
    }
    let parsed = parse_sps(sps).map_err(|_| EncodeError::Output("an SPS that can't be read"))?;
    let expected = parsed.profile_idc == 100
        && parsed.chroma_format_idc == 1
        && parsed.bit_depth_luma == 8
        && parsed.bit_depth_chroma == 8
        && parsed.frames_only
        && parsed.width == settings.width
        && parsed.height == settings.height;
    if !expected {
        return Err(EncodeError::Output(
            "an SPS for another profile, format or size",
        ));
    }
    Ok(ParameterSets {
        bytes: data.to_vec(),
        sps: parsed,
    })
}

/// Checks one picture's bitstream: Annex B from its first byte, with at least one slice, every
/// slice of an IDR picture if `idr` and of a non-IDR picture otherwise. Other NAL units (SEI,
/// access unit delimiters, parameter sets) may come with them.
pub fn check_picture(data: &[u8], idr: bool) -> Result<(), EncodeError> {
    if !starts_with_start_code(data) {
        return Err(EncodeError::Output("a picture without a start code"));
    }
    let wanted = if idr { IDR_SLICE } else { NON_IDR_SLICE };
    let mut slices = 0u32;
    for unit in annex_b(data) {
        match nal_type(unit) {
            Some(t) if t == wanted => slices += 1,
            Some(NON_IDR_SLICE | IDR_SLICE | 2..=4) => {
                return Err(EncodeError::Output("a slice of the wrong kind"));
            }
            _ => {}
        }
    }
    if slices == 0 {
        return Err(EncodeError::Output("a picture without a slice"));
    }
    Ok(())
}

/// H.265's NAL unit types (H.265 table 7-1).
const HEVC_IDR_W_RADL: u8 = 19;
const HEVC_IDR_N_LP: u8 = 20;
/// The last of TRAIL, TSA, STSA and RADL: the slices that may follow an IDR picture.
const HEVC_LAST_TRAILING: u8 = 7;
const HEVC_VPS: u8 = 32;
const HEVC_SPS: u8 = 33;
const HEVC_PPS: u8 = 34;

fn hevc_type(unit: &[u8]) -> Option<u8> {
    unit.first().map(|header| (header >> 1) & 0x3f)
}

/// Checks the H.265 parameter sets a driver wrote for `plan`: a VPS, an SPS and a PPS, as Annex
/// B, the SPS describing pictures of the planned size in the planned codec's profile, 4:2:0 at
/// its depth, and coded with exactly the planned block sizes and tools (coding tree, coding and
/// transform block sizes, both transform depths, asymmetric motion partitions, SAO and temporal
/// motion vector prediction). A driver changing any of those has written a stream other than
/// the one asked for: with a shallower transform depth, one NVIDIA driver's slices couldn't be
/// read (docs/observations/vulkan-h265-encode.md). Gives the sets back.
pub fn h265_parameter_sets(data: &[u8], plan: &Plan) -> Result<Vec<u8>, EncodeError> {
    if !starts_with_start_code(data) {
        return Err(EncodeError::Output("parameter sets without a start code"));
    }
    let units = annex_b(data);
    let [vps, sps, pps] = units.as_slice() else {
        return Err(EncodeError::Output("not one VPS, SPS and PPS"));
    };
    let types = [vps, sps, pps].map(|u| hevc_type(u));
    if types != [Some(HEVC_VPS), Some(HEVC_SPS), Some(HEVC_PPS)] {
        return Err(EncodeError::Output("not one VPS, SPS and PPS"));
    }
    let parsed = hevc::parse_sequence(sps, &Limits::default())
        .map_err(|_| EncodeError::Output("an SPS that can't be read"))?;
    let (settings, ten_bit) = (&plan.settings, plan.codec.ten_bit());
    let depth = if ten_bit { 2 } else { 0 };
    let expected = parsed.profile_tier_level.general.profile_idc == if ten_bit { 2 } else { 1 }
        && parsed.chroma_format_idc == 1
        && parsed.bit_depth_luma_minus8 == depth
        && parsed.bit_depth_chroma_minus8 == depth
        && parsed.cropped_size() == (settings.width, settings.height);
    if !expected {
        return Err(EncodeError::Output(
            "an SPS for another profile, format or size",
        ));
    }
    if plan.h265.is_none_or(|tools| !coded_with(&parsed, &tools)) {
        return Err(EncodeError::Output(
            "an SPS with other block sizes or tools than asked",
        ));
    }
    Ok(data.to_vec())
}

/// Whether `sps` is coded with exactly `tools`.
fn coded_with(sps: &hevc::Sps, tools: &Tools) -> bool {
    let log2_min_cb = sps.log2_min_luma_coding_block_size_minus3 + 3;
    let log2_min_tb = sps.log2_min_luma_transform_block_size_minus2 + 2;
    log2_min_cb == tools.log2_min_cb
        && log2_min_cb + sps.log2_diff_max_min_luma_coding_block_size == tools.log2_ctb
        && log2_min_tb == tools.log2_min_tb
        && log2_min_tb + sps.log2_diff_max_min_luma_transform_block_size == tools.log2_max_tb
        && sps.max_transform_hierarchy_depth_inter == tools.depth
        && sps.max_transform_hierarchy_depth_intra == tools.depth
        && sps.amp_enabled == tools.amp
        && sps.sample_adaptive_offset_enabled == tools.sao
        && sps.sps_temporal_mvp_enabled == tools.temporal_mvp
}

/// Checks one H.265 picture's bitstream: Annex B from its first byte, with at least one slice,
/// every slice an IDR slice if `idr` and otherwise one that may follow an IDR picture
/// (trailing, sub-layer switching or decodable leading). Other NAL units may come with them.
pub fn check_h265_picture(data: &[u8], idr: bool) -> Result<(), EncodeError> {
    if !starts_with_start_code(data) {
        return Err(EncodeError::Output("a picture without a start code"));
    }
    let mut slices = 0u32;
    for unit in annex_b(data) {
        let Some(t) = hevc_type(unit).filter(|&t| t < 32) else {
            continue;
        };
        let fits = if idr {
            matches!(t, HEVC_IDR_W_RADL | HEVC_IDR_N_LP)
        } else {
            t <= HEVC_LAST_TRAILING
        };
        if !fits {
            return Err(EncodeError::Output("a slice of the wrong kind"));
        }
        slices += 1;
    }
    if slices == 0 {
        return Err(EncodeError::Output("a picture without a slice"));
    }
    Ok(())
}

/// One segment written as it's encoded: the parameter sets, then each picture checked by
/// [`check_picture`], the first an IDR picture and the rest P pictures. An AV1 segment
/// ([`Segment::av1`]) is temporal units instead, each checked by [`super::av1::Units`].
pub struct Segment<'a> {
    codec: Codec,
    out: &'a mut dyn Write,
    parameter_sets: &'a [u8],
    pictures: u32,
    bytes: u64,
    /// AV1's reader of the units written, and the unit being put together.
    av1: Option<(super::av1::Units, Vec<u8>)>,
}

impl<'a> Segment<'a> {
    /// Starts an H.264 segment that writes to `out`, beginning with `parameter_sets`.
    pub fn new(out: &'a mut dyn Write, parameter_sets: &'a [u8]) -> Self {
        Self::for_codec(Codec::H264, out, parameter_sets)
    }

    /// Starts a segment of `codec` that writes to `out`, beginning with `parameter_sets`; its
    /// pictures are checked by [`check_picture`] or, for H.265, [`check_h265_picture`].
    pub fn for_codec(codec: Codec, out: &'a mut dyn Write, parameter_sets: &'a [u8]) -> Self {
        Self {
            codec,
            out,
            parameter_sets,
            pictures: 0,
            bytes: 0,
            av1: None,
        }
    }

    /// Starts an AV1 segment of frames of `size` that writes to `out` temporal units in the low
    /// overhead bitstream format, the first starting with `sequence_header` (one OBU), each read
    /// within `limits`.
    pub fn av1(
        out: &'a mut dyn Write,
        sequence_header: &'a [u8],
        size: [u32; 2],
        limits: &Limits,
    ) -> Self {
        Self {
            av1: Some((super::av1::Units::new(size, limits), Vec::new())),
            ..Self::for_codec(Codec::Av1, out, sequence_header)
        }
    }

    /// Checks and writes the next picture's bitstream: for AV1, one frame's OBUs as the driver
    /// wrote them.
    pub fn picture(&mut self, data: &[u8]) -> Result<(), EncodeError> {
        if let Some((units, unit)) = &mut self.av1 {
            unit.clear();
            units.push(self.parameter_sets, data, self.pictures == 0, unit)?;
            let unit = std::mem::take(unit);
            self.write(&unit)?;
            if let Some((_, kept)) = &mut self.av1 {
                *kept = unit;
            }
            self.pictures += 1;
            return Ok(());
        }
        if self.codec.is_hevc() {
            check_h265_picture(data, self.pictures == 0)?;
        } else {
            check_picture(data, self.pictures == 0)?;
        }
        if self.pictures == 0 {
            self.write(self.parameter_sets)?;
        }
        self.write(data)?;
        self.pictures += 1;
        Ok(())
    }

    /// The pictures written so far.
    pub fn pictures(&self) -> u32 {
        self.pictures
    }

    /// The bytes written so far, parameter sets included.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    fn write(&mut self, data: &[u8]) -> Result<(), EncodeError> {
        self.out
            .write_all(data)
            .map_err(|e| EncodeError::Write(e.kind()))?;
        self.bytes += data.len() as u64;
        Ok(())
    }
}

/// Whether `data` begins with a start code: `00 00 01`, after any number of zero bytes.
fn starts_with_start_code(data: &[u8]) -> bool {
    let zeros = data.iter().take_while(|&&b| b == 0).count();
    zeros >= 2 && data.get(zeros) == Some(&1)
}

fn nal_type(unit: &[u8]) -> Option<u8> {
    unit.first().map(|header| header & 0x1F)
}
