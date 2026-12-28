//! HEVC frames as MP4 and Matroska store them, each NAL unit after its length, turned into the
//! Annex B access units a transport stream carries (ITU-T H.265, annex B), with what ffmpeg's
//! conversion (`hevc_mp4toannexb`, then `dump_extra` at keyframes) and muxer add, as observed
//! (`docs/observations/ts-writing.md`): an access unit delimiter, and the configuration record's
//! units before every keyframe and again in every IRAP picture, before its own parameter sets.
//! Where a frame brings a parameter set of its own that the record's of the same kind and ID
//! differs from, as where two streams were joined, the record's is left out of that frame, so a
//! decoder meets no stale set before it.

use pieria_core::Error;
use pieria_headers::{config, hevc, nal};

/// The access unit delimiter ffmpeg's muxer puts first, with a 4-byte start code: NAL unit type
/// 35 in the base layer, temporal sub-layer 0, `pic_type` 2 (any slice types), then the stop
/// bit.
const DELIMITER: [u8; 7] = [0, 0, 0, 1, 0x46, 0x01, 0x50];
const START: [u8; 4] = [0, 0, 0, 1];

/// NAL unit types (H.265, table 7-1): the access unit delimiter.
const AUD: u8 = 35;

/// What goes before the Annex B access unit `frame`: a delimiter, unless it starts with one.
pub(super) fn delimiter_before(frame: &[u8]) -> &'static [u8] {
    match super::h264::first_unit(frame) {
        Some(header) if (header >> 1) & 0x3F == AUD => &[],
        _ => &DELIMITER,
    }
}

/// The NAL unit type in a unit's first byte.
fn unit_type(unit: &[u8]) -> u8 {
    unit.first().map_or(0xFF, |b| (b >> 1) & 0x3F)
}

/// A video, sequence or picture parameter set's type and ID; None for other units.
fn set_id(unit: &[u8]) -> Option<(u8, u8)> {
    let kind = unit_type(unit);
    let id = match kind {
        32 => hevc::video_id(unit).ok()?,
        33 => hevc::sequence_id(unit).ok()?,
        34 => hevc::picture_ids(unit).ok()?.0,
        _ => return None,
    };
    Some((kind, id))
}

/// Turns one HEVC stream's frames into Annex B access units.
#[derive(Debug, Clone)]
pub(super) struct AnnexB {
    length_size: u8,
    /// The units of the record's arrays in their order.
    units: Vec<Vec<u8>>,
    /// Every one of them after a 4-byte start code.
    record_units: Vec<u8>,
    /// Those a frame with sets of its own takes, kept between frames so its memory is reused.
    kept: Vec<u8>,
    /// The access unit being put together, kept between frames so its memory is reused.
    body: Vec<u8>,
}

impl AnnexB {
    /// From the stream's configuration record (`hvcC`, or Matroska's codec private data).
    pub fn new(record: &[u8]) -> Result<Self, Error> {
        let record = config::parse_hevc_config(record)?;
        let units: Vec<Vec<u8>> = record.arrays.into_iter().flat_map(|a| a.units).collect();
        let mut record_units = Vec::new();
        for unit in &units {
            record_units.extend_from_slice(&START);
            record_units.extend_from_slice(unit);
        }
        Ok(Self {
            length_size: record.nal_length_size,
            units,
            record_units,
            kept: Vec::new(),
            body: Vec::new(),
        })
    }

    /// The record's units for a frame of `units`, each after a start code: all of them, but
    /// those of a kind and ID the frame brings a different set of.
    fn record_for(&mut self, units: &[&[u8]]) -> &[u8] {
        let own: Vec<((u8, u8), &[u8])> = units
            .iter()
            .filter_map(|&u| set_id(u).map(|k| (k, u)))
            .collect();
        if own.is_empty() {
            return &self.record_units;
        }
        self.kept.clear();
        for unit in &self.units {
            let id = set_id(unit);
            let stale = own
                .iter()
                .any(|&(k, u)| Some(k) == id && u != unit.as_slice());
            if !stale {
                self.kept.extend_from_slice(&START);
                self.kept.extend_from_slice(unit);
            }
        }
        &self.kept
    }

    /// Appends the access unit made from `frame` to `out`:
    /// - an access unit delimiter, unless the frame has one;
    /// - for a keyframe, the record's units, unless the frame starts with them;
    /// - the frame's units, with the record's units again in an IRAP picture (one with a slice
    ///   of types 16 to 23): before the first video, sequence or picture parameter set ahead of
    ///   its first such slice, else right before that slice. Every unit gets a 4-byte start
    ///   code.
    ///
    /// The record's units are those [`Self::record_for`] keeps: all of them unless the frame
    /// brings a different set of a kind and ID they hold.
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
        let mut body = std::mem::take(&mut self.body);
        body.clear();
        body.reserve(frame.len() + self.record_units.len() + 16);
        let record = self.record_for(&units);
        let irap = units
            .iter()
            .position(|&u| (16..=23).contains(&unit_type(u)));
        let insert_at = irap.map(|i| {
            let before = units.get(..i).unwrap_or_default();
            before
                .iter()
                .position(|&u| (32..=34).contains(&unit_type(u)))
                .unwrap_or(i)
        });
        for (i, &unit) in units.iter().enumerate() {
            if insert_at == Some(i) {
                body.extend_from_slice(record);
            }
            body.extend_from_slice(&START);
            body.extend_from_slice(unit);
        }
        if !units.iter().any(|&u| unit_type(u) == AUD) {
            out.extend_from_slice(&DELIMITER);
        }
        if keyframe && !body.starts_with(record) {
            out.extend_from_slice(record);
        }
        out.extend_from_slice(&body);
        self.body = body;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
