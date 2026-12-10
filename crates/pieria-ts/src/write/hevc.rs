//! HEVC frames as MP4 and Matroska store them, each NAL unit after its length, turned into the
//! Annex B access units a transport stream carries (ITU-T H.265, annex B), with what ffmpeg's
//! conversion (`hevc_mp4toannexb`, then `dump_extra` at keyframes) and muxer add, as observed
//! (`docs/observations/ts-writing.md`): an access unit delimiter, and the configuration record's
//! units before every keyframe and before every IRAP picture's first slice.

use pieria_core::Error;
use pieria_headers::{config, nal};

/// The access unit delimiter ffmpeg's muxer puts first, with a 4-byte start code: NAL unit type
/// 35 in the base layer, temporal sub-layer 0, `pic_type` 2 (any slice types), then the stop
/// bit.
const DELIMITER: [u8; 7] = [0, 0, 0, 1, 0x46, 0x01, 0x50];
const START: [u8; 4] = [0, 0, 0, 1];

/// NAL unit types (H.265, table 7-1): the access unit delimiter.
const AUD: u8 = 35;

/// The NAL unit type in a unit's first byte.
fn unit_type(unit: &[u8]) -> u8 {
    unit.first().map_or(0xFF, |b| (b >> 1) & 0x3F)
}

/// Turns one HEVC stream's frames into Annex B access units.
#[derive(Debug, Clone)]
pub(super) struct AnnexB {
    length_size: u8,
    /// Every unit of the record's arrays in their order, each after a 4-byte start code.
    record_units: Vec<u8>,
    /// The access unit being put together, kept between frames so its memory is reused.
    body: Vec<u8>,
}

impl AnnexB {
    /// From the stream's configuration record (`hvcC`, or Matroska's codec private data).
    pub fn new(record: &[u8]) -> Result<Self, Error> {
        let record = config::parse_hevc_config(record)?;
        let mut record_units = Vec::new();
        for unit in record.arrays.iter().flat_map(|a| &a.units) {
            record_units.extend_from_slice(&START);
            record_units.extend_from_slice(unit);
        }
        Ok(Self {
            length_size: record.nal_length_size,
            record_units,
            body: Vec::new(),
        })
    }

    /// Appends the access unit made from `frame` to `out`:
    /// - an access unit delimiter, unless the frame has one;
    /// - for a keyframe, the record's units, unless the frame starts with them;
    /// - the frame's units, with the record's units again before the first slice of an IRAP
    ///   picture (types 16 to 23), whatever parameter sets the frame holds. Every unit gets a
    ///   4-byte start code.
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
        let body = &mut self.body;
        body.clear();
        body.reserve(frame.len() + self.record_units.len() + 16);
        let mut inserted = false;
        for &unit in &units {
            if (16..=23).contains(&unit_type(unit)) && !inserted {
                body.extend_from_slice(&self.record_units);
                inserted = true;
            }
            body.extend_from_slice(&START);
            body.extend_from_slice(unit);
        }
        if !units.iter().any(|&u| unit_type(u) == AUD) {
            out.extend_from_slice(&DELIMITER);
        }
        if keyframe && !body.starts_with(&self.record_units) {
            out.extend_from_slice(&self.record_units);
        }
        out.extend_from_slice(body);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
