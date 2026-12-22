//! Stateless HEVC fragments for a single HLS map. The map has to be complete
//! even when the first media request starts hours into the file.

use pieria_core::{Error, Limits, Source};
use pieria_fmp4::{SampleEntry, VideoCodec};
use pieria_headers::{config, hevc, nal};
use pieria_probe::{Codec, Details};

use super::{Fmp4, Streams, colour, unsupported};
use crate::{Chunk, File, Tracks, dolby_vision};

/// A single independently requested HEVC fragment or its initialization segment.
/// The source timeline moves forward ten seconds to hold leading decode times.
pub struct HevcFragment {
    mux: Fmp4,
    config: config::HevcConfig,
}

impl HevcFragment {
    /// Prepare an hvc1 description for the same selection on every request.
    /// Refuse layers, side data or codecs that this copy cannot preserve.
    pub fn new<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let Details::Video(v) = &streams.video.details else {
            return Err(unsupported("a missing video stream"));
        };
        if streams
            .audio
            .is_some_and(|a| !matches!(a.codec, Codec::Aac | Codec::Ac3 | Codec::Eac3))
        {
            return Err(unsupported(
                "host fragment audio other than AAC, AC-3 or E-AC-3",
            ));
        }
        if v.dolby_vision.is_some()
            || dolby_vision::other_layer_track(file, tracks.video)
            || dolby_vision::source_record(file, tracks.video)?.is_some()
        {
            return Err(unsupported("Dolby Vision in a host fragment"));
        }
        if streams.video.codec != Codec::Hevc || v.parameter_sets_in_stream_only {
            return Err(unsupported("a host fragment without configured HEVC"));
        }
        let missing = || unsupported("an unknown HEVC track");
        let extra = match file {
            File::Matroska(mkv) => {
                let t = mkv
                    .tracks
                    .iter()
                    .find(|t| t.number == tracks.video)
                    .ok_or_else(missing)?;
                if !t.block_additions.is_empty() || t.max_block_addition_id != 0 {
                    return Err(unsupported("Matroska block additions in a host fragment"));
                }
                colour::matroska(t.video.as_ref().and_then(|v| v.colour), v.colour)?
            }
            File::Mp4(mp4) => {
                let t = mp4
                    .tracks
                    .iter()
                    .find(|t| u64::from(t.id) == tracks.video)
                    .ok_or_else(missing)?;
                let [entry] = t.entries.as_slice() else {
                    return Err(unsupported("changing HEVC sample descriptions"));
                };
                if !matches!(&entry.format.0, b"hvc1" | b"hev1") {
                    return Err(unsupported("a host fragment outside hvc1 or hev1"));
                }
                colour::mp4(entry, v.colour)?
            }
            File::Avi(..) => return Err(unsupported("host fragments from AVI")),
        };
        let mut mux = Fmp4::new(source, file, tracks, streams, 10_000_000_000, limits)?;
        let video = mux.tracks.first_mut().ok_or_else(missing)?;
        video.extra = extra;
        let SampleEntry::Video {
            codec: VideoCodec::Hevc { config, .. },
            ..
        } = &mut video.entry
        else {
            return Err(missing());
        };
        let config = complete(config)?;
        Ok(Self { mux, config })
    }

    /// The ftyp and moov for this track selection.
    pub fn init(&self) -> Result<Vec<u8>, Error> {
        self.mux.init()
    }

    /// One moof and mdat for the entire requested interval. The host supplies
    /// the one-based sequence so seeking and retries never depend on visit order.
    pub fn fragment(mut self, mut chunk: Chunk, sequence: u32) -> Result<Vec<u8>, Error> {
        if sequence == 0 || !chunk.video.first().is_some_and(|v| v.keyframe) {
            return Err(unsupported(
                "a missing sequence or HEVC random access point",
            ));
        }
        for (index, frame) in chunk.video.iter_mut().enumerate() {
            sample(&mut frame.data, &self.config, frame.keyframe)?;
            // The host seeks by HLS interval. Advertise only its entry point
            // as independently seekable in our single-run fragment.
            frame.keyframe = index == 0;
        }
        self.mux.sequence = sequence;
        self.mux.fragment(&chunk)?;
        Ok(self.mux.out)
    }
}

fn check(unit: &[u8]) -> Result<hevc::NalHeader, Error> {
    let h = hevc::nal_header(unit)?;
    if h.nuh_layer_id != 0 || matches!(h.nal_unit_type, 62 | 63) {
        return Err(unsupported(
            "Dolby Vision or layered HEVC in a host fragment",
        ));
    }
    Ok(h)
}

// Keep every array including prefix SEI. Mark VPS, SPS and PPS complete,
// as observed in docs/observations/avc-hevc-configuration-records.md.
fn complete(bytes: &mut [u8]) -> Result<config::HevcConfig, Error> {
    let config = config::parse_hevc_config(bytes)?;
    let invalid = || unsupported("incomplete HEVC parameter sets");
    let mut at = 23;
    for a in &config.arrays {
        if (32..=34).contains(&a.nal_type) {
            *bytes.get_mut(at).ok_or_else(invalid)? |= 0x80;
        }
        at += 3;
        for unit in &a.units {
            if check(unit)?.nal_unit_type != a.nal_type {
                return Err(invalid());
            }
            at += 2 + unit.len();
        }
    }
    if at != bytes.len() {
        return Err(invalid());
    }
    let one = |kind| {
        let mut units = config.units(kind);
        let unit = units.next().ok_or_else(invalid)?;
        if units.next().is_some() {
            return Err(unsupported("multiple HEVC parameter sets of one type"));
        }
        Ok(unit)
    };
    let vps_id = hevc::video_id(one(32)?)?;
    let sps = one(33)?;
    let (_, sps_id) = hevc::picture_ids(one(34)?)?;
    // As for Annex B input, the first four bits after the SPS NAL header
    // name its VPS. A standalone hvc1 map needs a complete chain.
    if sps.get(2).map(|byte| byte >> 4) != Some(vps_id)
        || hevc::parse_sps(sps)?.id != u32::from(sps_id)
    {
        return Err(invalid());
    }
    Ok(config)
}

// hvc1 carries the parameter sets in the map. Remove exact repetitions
// only. A replacement needs a new map and must never be silently dropped.
fn sample(data: &mut Vec<u8>, config: &config::HevcConfig, key: bool) -> Result<(), Error> {
    let size = usize::from(config.nal_length_size);
    let units = nal::length_prefixed(data, config.nal_length_size)?;
    let mut rewritten = None;
    let mut at = 0;
    let mut picture = false;
    for unit in units {
        let h = check(unit)?;
        let end = at + size + unit.len();
        if h.is_slice() {
            if !picture && key && !h.is_irap() {
                return Err(unsupported(
                    "an HEVC keyframe without a random access point",
                ));
            }
            picture = true;
        }
        if (32..=34).contains(&h.nal_unit_type) {
            if config.units(h.nal_unit_type).next() != Some(unit) {
                return Err(unsupported("changing HEVC parameter sets"));
            }
            if rewritten.is_none() {
                rewritten = Some(data.get(..at).unwrap_or_default().to_vec());
            }
        } else if let Some(out) = &mut rewritten {
            out.extend_from_slice(data.get(at..end).unwrap_or_default());
        }
        at = end;
    }
    if !picture {
        return Err(unsupported("an HEVC sample without a picture"));
    }
    if let Some(out) = rewritten {
        *data = out;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Vec<u8> {
        let movie = include_bytes!("../../tests/files/hevc-hdr.mp4");
        let m = pieria_mp4::read(movie.as_slice(), &Limits::default()).unwrap();
        m.tracks[0].entries[0].atom(b"hvcC").unwrap().to_vec()
    }

    fn prefixed(unit: &[u8]) -> Vec<u8> {
        [(unit.len() as u32).to_be_bytes().as_slice(), unit].concat()
    }

    #[test]
    fn hvc1_removes_only_identical_parameter_sets_and_keeps_sei() {
        let mut bytes = record();
        bytes[23] &= 0x7f;
        let config = complete(&mut bytes).unwrap();
        assert_eq!(bytes[23] & 0x80, 0x80);
        let idr = prefixed(&[38, 1, 0x80]);
        let sei = prefixed(&[78, 1, 144, 4, 3, 232, 1, 144, 0x80]);
        let vps = prefixed(config.units(32).next().unwrap());
        let mut data = [vps.clone(), sei.clone(), idr.clone()].concat();
        sample(&mut data, &config, true).unwrap();
        assert_eq!(data, [sei, idr.clone()].concat());
        let mut changed = [vps, idr].concat();
        changed[6] ^= 1;
        assert!(sample(&mut changed, &config, true).is_err());
    }

    #[test]
    fn the_sequence_must_name_the_supplied_video_parameter_set() {
        let mut bytes = record();
        let config = config::parse_hevc_config(&bytes).unwrap();
        let sps = config.units(33).next().unwrap();
        let start = bytes
            .windows(sps.len())
            .position(|part| part == sps)
            .unwrap();
        bytes[start + 2] ^= 0x10;
        assert!(complete(&mut bytes).is_err());
    }

    #[test]
    fn refuses_missing_arrays_rpu_malformed_lengths_and_false_sync_points() {
        let mut record = record();
        let c = complete(&mut record).unwrap();
        record.truncate(23);
        record[22] = 0;
        assert!(complete(&mut record).is_err());
        for mut bytes in [
            prefixed(&[124, 1, 0x80]),
            prefixed(&[2, 1, 0x80]),
            vec![0, 0, 0, 127, 38, 1],
        ] {
            assert!(sample(&mut bytes, &c, true).is_err());
        }
    }
}
