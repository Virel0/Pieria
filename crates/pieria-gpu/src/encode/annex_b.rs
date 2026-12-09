//! The encoder's output as an Annex B byte stream (ITU-T H.264, annex B): the parameter sets the
//! driver wrote, checked against what was asked, then each picture's NAL units, each segment
//! starting with the parameter sets again so it decodes on its own.

use std::io::Write;

use pieria_headers::h264::{H264Sps, parse_sps};
use pieria_headers::nal::annex_b;

use super::{EncodeError, Settings};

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

/// One segment written as it's encoded: the parameter sets, then each picture checked by
/// [`check_picture`], the first an IDR picture and the rest P pictures.
pub struct Segment<'a> {
    out: &'a mut dyn Write,
    parameter_sets: &'a [u8],
    pictures: u32,
    bytes: u64,
}

impl<'a> Segment<'a> {
    /// Starts a segment that writes to `out`, beginning with `parameter_sets`.
    pub fn new(out: &'a mut dyn Write, parameter_sets: &'a [u8]) -> Self {
        Self {
            out,
            parameter_sets,
            pictures: 0,
            bytes: 0,
        }
    }

    /// Checks and writes the next picture's bitstream.
    pub fn picture(&mut self, data: &[u8]) -> Result<(), EncodeError> {
        check_picture(data, self.pictures == 0)?;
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
