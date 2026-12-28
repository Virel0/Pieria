//! H.264 frames as MP4 and Matroska store them, each NAL unit after its length, turned into the
//! Annex B access units a transport stream carries (ITU-T H.264, annex B), with what ffmpeg's
//! conversion and muxer add, as observed (`docs/observations/ts-writing.md`): an access unit
//! delimiter, and the parameter sets before every keyframe.

use pieria_core::Error;
use pieria_headers::{config, nal};

/// The access unit delimiter ffmpeg's muxer puts first, with a 4-byte start code: NAL unit type
/// 9, its primary picture type 7 (any slice types), then the stop bit.
const DELIMITER: [u8; 6] = [0, 0, 0, 1, 0x09, 0xF0];
const LONG_START: [u8; 4] = [0, 0, 0, 1];
const SHORT_START: [u8; 3] = [0, 0, 1];

/// NAL unit types (H.264, table 7-1).
const IDR_SLICE: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
const AUD: u8 = 9;

/// What goes before the Annex B access unit `frame`: a delimiter, unless it starts with one.
pub(super) fn delimiter_before(frame: &[u8]) -> &'static [u8] {
    match first_unit(frame) {
        Some(header) if header & 0x1F == AUD => &[],
        _ => &DELIMITER,
    }
}

/// The first byte of the first NAL unit of `frame`, which start codes come before.
pub(super) fn first_unit(frame: &[u8]) -> Option<u8> {
    let zeros = frame.iter().take_while(|&&b| b == 0).count();
    let start = frame.get(zeros).filter(|&&b| zeros >= 2 && b == 1);
    start.and_then(|_| frame.get(zeros + 1).copied())
}

/// Turns one H.264 stream's frames into Annex B access units.
#[derive(Debug, Clone)]
pub(super) struct AnnexB {
    length_size: u8,
    /// The record's sequence and picture parameter sets, each after a 4-byte start code.
    parameter_sets: Vec<u8>,
    /// The access unit being put together, kept between frames so its memory is reused.
    body: Vec<u8>,
}

impl AnnexB {
    /// From the stream's configuration record.
    pub fn new(record: &[u8]) -> Result<Self, Error> {
        let record = config::parse_avc_config(record)?;
        let mut parameter_sets = Vec::new();
        for set in record.sps.iter().chain(&record.pps) {
            parameter_sets.extend_from_slice(&LONG_START);
            parameter_sets.extend_from_slice(set);
        }
        Ok(Self {
            length_size: record.nal_length_size,
            parameter_sets,
            body: Vec::new(),
        })
    }

    /// Appends the access unit made from `frame` to `out`:
    /// - an access unit delimiter, unless the frame has one;
    /// - for a keyframe, the record's parameter sets, unless the frame starts with them;
    /// - the frame's NAL units, with the record's parameter sets before its first IDR slice
    ///   when the frame has no parameter sets of its own before it. The first unit written for
    ///   the frame and every parameter set get a 4-byte start code, the others a 3-byte one.
    pub fn convert(
        &mut self,
        frame: &[u8],
        keyframe: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let units = nal::length_prefixed(frame, self.length_size)?;
        if units.is_empty() {
            return Err(Error::Invalid {
                at: 0,
                what: "a video frame without NAL units",
            });
        }
        let kind = |unit: &[u8]| unit.first().map_or(0, |b| b & 0x1F);
        let body = &mut self.body;
        body.clear();
        body.reserve(frame.len() + self.parameter_sets.len() + 16);
        let (mut sps, mut pps, mut inserted) = (false, false, false);
        for &unit in &units {
            let t = kind(unit);
            sps |= t == SPS;
            pps |= t == PPS;
            if t == IDR_SLICE && !(sps && pps) && !inserted {
                body.extend_from_slice(&self.parameter_sets);
                inserted = true;
            }
            if body.is_empty() || t == SPS || t == PPS {
                body.extend_from_slice(&LONG_START);
            } else {
                body.extend_from_slice(&SHORT_START);
            }
            body.extend_from_slice(unit);
        }
        if !units.iter().any(|&u| kind(u) == AUD) {
            out.extend_from_slice(&DELIMITER);
        }
        if keyframe && !body.starts_with(&self.parameter_sets) {
            out.extend_from_slice(&self.parameter_sets);
        }
        out.extend_from_slice(body);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
