//! An encoder's Annex B output turned into the samples containers store: one access unit per
//! picture, each NAL unit after a 4-byte length, the parameter sets taken out into the stream's
//! configuration record (`avcC`, `hvcC`), as MP4, Matroska and the MPEG-TS writer take them.
//! AV1's output, temporal units of OBUs, becomes one sample per temporal unit without its
//! temporal delimiter (AV1 Codec ISO Media File Format Binding, 2.4; Matroska's AV1 mapping
//! stores a block the same way), the sequence header left in the units that start with one, as
//! a sync sample must hold it, and noted for the stream's record (`av1C`, Matroska's
//! `CodecPrivate`).
//!
//! The encoders here write IDR and P pictures in the order they were given, the parameter sets
//! before each IDR picture, so a picture starts at its first slice (H.264's `first_mb_in_slice`
//! of 0, H.265's `first_slice_segment_in_pic_flag`), and any units before that slice that
//! aren't slices belong to it.

use pieria_core::{Error, Limits};
use pieria_headers::av1::{kind, obus, temporal_units, write_av1_config};
use pieria_headers::{config, nal};

use super::encoders::VideoCodec;

mod saying;

pub(crate) use saying::Saying;

/// One encoded picture, as a container stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sample {
    /// Its NAL units, each after a 4-byte big-endian length, the parameter sets left out.
    pub(crate) data: Vec<u8>,
    /// Whether it's an IDR picture.
    pub(crate) keyframe: bool,
}

/// The parameter sets the stream's record is made from, as the first segment had them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ParameterSets {
    /// H.265's video parameter set.
    pub(crate) vps: Option<Vec<u8>>,
    /// The sequence parameter set, or AV1's sequence header OBU, which plays its part.
    pub(crate) sps: Option<Vec<u8>>,
    pub(crate) pps: Option<Vec<u8>>,
    /// The picture parameter sets after the first: H.265 through VA-API at a bitrate has several.
    pub(crate) more_pps: Vec<Vec<u8>>,
}

impl ParameterSets {
    /// The configuration record for samples of 4-byte lengths.
    pub(crate) fn record(&self, codec: VideoCodec) -> Result<Vec<u8>, Error> {
        let missing = Error::Invalid {
            at: 0,
            what: "an encoder's output without its parameter sets",
        };
        if codec == VideoCodec::Av1 {
            let header = self.sps.as_ref().ok_or(missing)?;
            return write_av1_config(header);
        }
        let (Some(sps), Some(pps)) = (&self.sps, &self.pps) else {
            return Err(missing);
        };
        match codec {
            VideoCodec::H264 => config::write_avc_config(sps, pps),
            VideoCodec::H265 => {
                let vps = self.vps.as_ref().ok_or(missing)?;
                let mut pictures = vec![pps.as_slice()];
                pictures.extend(self.more_pps.iter().map(Vec::as_slice));
                config::write_hevc_config_of([&[vps], &[sps], &pictures], &Limits::default())
            }
            VideoCodec::Av1 => Err(missing),
        }
    }
}

/// What a NAL unit is, for splitting a stream into pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Vps,
    Sps,
    Pps,
    /// A slice: whether it's an IDR picture's, and whether it's its picture's first.
    Slice {
        idr: bool,
        first: bool,
    },
    Other,
}

/// What `unit` (header first) is in `codec`; AV1's output isn't NAL units, so nothing of it is
/// one.
fn unit(codec: VideoCodec, unit: &[u8]) -> Unit {
    match codec {
        VideoCodec::Av1 => Unit::Other,
        VideoCodec::H264 => {
            let kind = unit.first().map_or(0, |h| h & 0x1F);
            // first_mb_in_slice is ue(v): 0 is the single bit 1.
            let first = unit.get(1).is_some_and(|b| b & 0x80 != 0);
            match kind {
                1 | 5 => Unit::Slice {
                    idr: kind == 5,
                    first,
                },
                7 => Unit::Sps,
                8 => Unit::Pps,
                _ => Unit::Other,
            }
        }
        VideoCodec::H265 => {
            let kind = unit.first().map_or(0, |h| (h >> 1) & 0x3F);
            let first = unit.get(2).is_some_and(|b| b & 0x80 != 0);
            match kind {
                0..=31 => Unit::Slice {
                    idr: matches!(kind, 19 | 20),
                    first,
                },
                32 => Unit::Vps,
                33 => Unit::Sps,
                34 => Unit::Pps,
                _ => Unit::Other,
            }
        }
    }
}

/// Splits `annex_b`, one call's output of an encoder of `codec`, into its pictures in order,
/// noting in `sets` the parameter sets it carries that `sets` doesn't hold yet. Refused: a
/// slice before any picture's first, and parameter sets that differ from those noted, as
/// every segment of a stream shares one record.
pub(crate) fn samples(
    codec: VideoCodec,
    annex_b: &[u8],
    sets: &mut ParameterSets,
) -> Result<Vec<Sample>, Error> {
    samples_saying(codec, annex_b, sets, None)
}

/// [`samples`], the sequence parameter sets and key pictures saying what `saying` does besides.
pub(crate) fn samples_saying(
    codec: VideoCodec,
    annex_b: &[u8],
    sets: &mut ParameterSets,
    saying: Option<&Saying>,
) -> Result<Vec<Sample>, Error> {
    if codec == VideoCodec::Av1 {
        return av1_samples(annex_b, sets);
    }
    let mut out: Vec<Sample> = Vec::new();
    let mut leading: Vec<&[u8]> = Vec::new();
    // The stream's first picture is led by every set there is.
    let opening = sets.pps.is_none();
    for data in nal::annex_b(annex_b) {
        let kind = unit(codec, data);
        let slot = match kind {
            Unit::Vps => Some(&mut sets.vps),
            Unit::Sps => Some(&mut sets.sps),
            Unit::Pps => Some(&mut sets.pps),
            Unit::Slice { .. } | Unit::Other => None,
        };
        if let Some(slot) = slot {
            let said = saying.filter(|_| kind == Unit::Sps);
            let said = said.and_then(|s| s.sequence(codec, data));
            let data = said.as_deref().unwrap_or(data);
            let another = kind == Unit::Pps && slot.as_ref().is_some_and(|first| first != data);
            if another && codec == VideoCodec::H265 {
                if opening && out.is_empty() {
                    sets.more_pps.push(data.to_vec());
                } else if !sets.more_pps.iter().any(|known| known == data) {
                    return Err(invalid(CHANGED));
                }
            } else {
                note(slot, data)?;
            }
            continue;
        }
        match kind {
            Unit::Slice { idr, first: true } => {
                let mut sample = Sample {
                    data: Vec::with_capacity(data.len() + 64),
                    keyframe: idr,
                };
                for u in leading.drain(..) {
                    push(&mut sample.data, u);
                }
                for u in saying.filter(|_| idr).iter().flat_map(|s| s.messages()) {
                    push(&mut sample.data, u);
                }
                push(&mut sample.data, data);
                out.push(sample);
            }
            Unit::Slice { first: false, .. } => {
                let sample = out
                    .last_mut()
                    .filter(|_| leading.is_empty())
                    .ok_or(invalid("a slice that starts no picture before any picture"))?;
                push(&mut sample.data, data);
            }
            _ => leading.push(data),
        }
    }
    // Units after the last slice (an end of sequence, say) stay with the last picture.
    if let Some(sample) = out.last_mut() {
        for u in leading {
            push(&mut sample.data, u);
        }
    }
    Ok(out)
}

/// Splits `stream`, one call's output of the AV1 encoder (temporal units of OBUs in the low
/// overhead format, each starting with its temporal delimiter), into one sample per temporal
/// unit, its OBUs as they are less the temporal delimiter, noting the sequence header in `sets`
/// in the SPS's place.
/// A unit with a sequence header is a key frame's: the encoder writes one before each key frame
/// and nowhere else, and checked that each such unit shows a key frame. A sequence header that
/// differs from the one noted before is refused, as every segment shares one record.
fn av1_samples(stream: &[u8], sets: &mut ParameterSets) -> Result<Vec<Sample>, Error> {
    let mut out = Vec::new();
    for unit in temporal_units(stream, &Limits::default())? {
        let mut sample = Sample {
            data: Vec::with_capacity(unit.len()),
            keyframe: false,
        };
        for obu in obus(unit)? {
            let bytes = unit
                .get(obu.offset..obu.payload_offset + obu.payload.len())
                .ok_or(invalid("an OBU past its temporal unit"))?;
            match obu.obu_type {
                kind::TEMPORAL_DELIMITER => continue,
                kind::SEQUENCE_HEADER => {
                    note(&mut sets.sps, bytes)?;
                    sample.keyframe = true;
                }
                _ => {}
            }
            sample.data.extend_from_slice(bytes);
        }
        out.push(sample);
    }
    Ok(out)
}

const CHANGED: &str = "parameter sets that change between segments";

/// Notes a parameter set in `slot`, refusing one that differs from the set noted before.
fn note(slot: &mut Option<Vec<u8>>, data: &[u8]) -> Result<(), Error> {
    match slot {
        Some(known) if known.as_slice() != data => Err(invalid(CHANGED)),
        Some(_) => Ok(()),
        None => {
            *slot = Some(data.to_vec());
            Ok(())
        }
    }
}

/// Appends `unit` after its 4-byte length.
fn push(out: &mut Vec<u8>, unit: &[u8]) {
    let length = u32::try_from(unit.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(unit);
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
