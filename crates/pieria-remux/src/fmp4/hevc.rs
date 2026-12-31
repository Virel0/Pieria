//! Stateless HEVC fragments for a single HLS map. The map has to be complete
//! even when the first media request starts hours into the file.

use pieria_core::{Error, Limits, Source};
use pieria_fmp4::{SampleEntry, VideoCodec};
use pieria_headers::{config, hevc, nal};
use pieria_probe::{Codec, Details};

use super::{Fmp4, Streams, colour, unsupported};
use crate::{Chunk, File, Tracks, dolby_vision};

mod vision;

/// A single independently requested HEVC fragment or its initialization segment.
/// The source timeline moves forward ten seconds to hold leading decode times.
pub struct HevcFragment {
    mux: Fmp4,
    config: config::HevcConfig,
    vision: vision::Pictures,
}

impl HevcFragment {
    /// Prepare an hvc1 or explicitly requested dvh1 description for the same selection on every request.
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
        let vision = streams.dolby_vision;
        let record = dolby_vision::source_record(file, tracks.video)?;
        if dolby_vision::other_layer_track(file, tracks.video)
            || vision != v.dolby_vision.is_some()
            || vision != record.is_some()
        {
            return Err(unsupported(
                "missing, layered or unrequested Dolby Vision in a host fragment",
            ));
        }
        if streams.video.codec != Codec::Hevc || (v.parameter_sets_in_stream_only && !vision) {
            return Err(unsupported("a host fragment without configured HEVC"));
        }
        if let Some((dv, _)) = &record {
            vision::record(dv, v)?;
        }
        let convert = crate::To81::new(file, tracks, streams)?;
        if streams.dolby_vision_to_81 && convert.is_none() {
            return Err(unsupported(
                "Profile 8.1 conversion requires Dolby Vision Profile 7",
            ));
        }
        let mut first = None;
        let missing = || unsupported("an unknown HEVC track");
        let extra = match file {
            File::Matroska(mkv) => {
                let t = mkv
                    .tracks
                    .iter()
                    .find(|t| t.number == tracks.video)
                    .ok_or_else(missing)?;
                if t.block_additions.len() != usize::from(vision) || t.max_block_addition_id != 0 {
                    return Err(unsupported("Matroska block additions in a host fragment"));
                }
                if vision {
                    // A configuration can advertise an enhancement layer even
                    // when the actual access unit is empty or malformed.
                    first = Some(vision::first_matroska(source, mkv, t.number, limits)?);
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
                vision::check_entry(entry, vision)?;
                if vision {
                    first = Some(vision::first(source, t, limits)?);
                }
                colour::mp4(entry, v.colour)?
            }
            File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => {
                return Err(unsupported(
                    "host fragments from other than Matroska or MP4",
                ));
            }
        };
        let mut mux = Fmp4::new(source, file, tracks, streams, 10_000_000_000, limits)?;
        let video = mux.tracks.first_mut().ok_or_else(missing)?;
        video.extra = extra;
        let SampleEntry::Video {
            codec:
                VideoCodec::Hevc {
                    config,
                    dolby_vision,
                },
            ..
        } = &mut video.entry
        else {
            return Err(missing());
        };
        if dolby_vision.is_some() && v.parameter_sets_in_stream_only {
            let picture = first.as_deref().ok_or_else(missing)?;
            *config = vision::recover(config, picture, limits)?;
        }
        let config = complete(config)?;
        let profile = v.dolby_vision.map(|dv| dv.profile);
        if let Some(mut picture) = first {
            // Don't prime a later fragment with this first picture's metadata.
            vision::Pictures::new(profile, convert.clone()).check(&mut picture, &config, true)?;
        }
        Ok(Self {
            mux,
            config,
            vision: vision::Pictures::new(profile, convert),
        })
    }

    /// Add an independently encoded AAC LC stereo track to a video-only selection.
    /// Supply raw AAC frames with PTS and duration in 48 kHz ticks in the chunk.
    pub fn add_stereo_aac(&mut self, language: Option<&str>) -> Result<(), Error> {
        self.add_host_aac(language, crate::HostAac::Stereo)
    }

    /// Add raw AAC LC in the chosen layout to a video-only selection.
    /// Count the supplied frames' timestamps and durations at 48 kHz.
    pub fn add_host_aac(
        &mut self,
        language: Option<&str>,
        layout: crate::HostAac,
    ) -> Result<(), Error> {
        self.mux.add_host_aac(language, layout)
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
            self.vision
                .check(&mut frame.data, &self.config, frame.keyframe)?;
            // The host seeks by HLS interval. Advertise only its entry point
            // as independently seekable in our single-run fragment.
            frame.keyframe = index == 0;
        }
        self.mux.sequence = sequence;
        self.mux.fragment(&chunk)?;
        Ok(self.mux.out)
    }
}

fn check(h: hevc::NalHeader) -> Result<hevc::NalHeader, Error> {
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
            if check(hevc::nal_header(unit)?)?.nal_unit_type != a.nal_type {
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
fn sample(
    data: &mut Vec<u8>,
    config: &config::HevcConfig,
    key: bool,
    mut vision: Option<&mut vision::State>,
) -> Result<(), Error> {
    let size = usize::from(config.nal_length_size);
    let units = nal::length_prefixed(data, config.nal_length_size)?;
    let mut rewritten = None;
    let mut at = 0;
    let mut picture = false;
    let mut metadata = false;
    let mut enhancement = None;
    let dual = vision.as_ref().is_some_and(|state| state.dual);
    for unit in units {
        let h = hevc::nal_header(unit)?;
        if h.nal_unit_type == 63
            && dual
            && picture
            && !metadata
            && let Some(state) = vision.as_deref_mut()
        {
            enhancement
                .get_or_insert_with(vision::Enhancement::default)
                .push(unit, key, state)?;
        } else if h.nal_unit_type == 62
            && !metadata
            && picture
            && let Some(state) = vision.as_deref_mut()
        {
            state.rpu(unit)?;
            metadata = true;
        } else {
            check(h)?;
        }
        let end = at + size + unit.len();
        if h.is_slice() {
            if vision.is_some() && unit.get(2).map(|byte| byte & 0x80 != 0) != Some(!picture) {
                return Err(unsupported(
                    "an incomplete or repeated Dolby Vision base picture",
                ));
            }
            if metadata || enhancement.is_some() {
                return Err(unsupported(
                    "Dolby Vision data preceding the end of a base picture",
                ));
            }
            if !picture && key && !h.is_irap() {
                return Err(unsupported(
                    "an HEVC keyframe without a random access point",
                ));
            }
            picture = true;
        }
        let parameter = (32..=34).contains(&h.nal_unit_type);
        if parameter && config.units(h.nal_unit_type).next() != Some(unit) {
            return Err(unsupported("changing HEVC parameter sets"));
        }
        if parameter
            || (matches!(h.nal_unit_type, 62 | 63) && vision.as_ref().is_some_and(|v| v.base))
        {
            if rewritten.is_none() {
                rewritten = Some(data.get(..at).unwrap_or_default().to_vec());
            }
        } else if let Some(out) = &mut rewritten {
            out.extend_from_slice(data.get(at..end).unwrap_or_default());
        }
        at = end;
    }
    if dual && !enhancement.is_some_and(|layer| layer.picture) {
        return Err(unsupported("missing Dolby Vision enhancement picture"));
    }
    if vision.is_some() && !metadata {
        return Err(unsupported("missing Dolby Vision RPU in a host fragment"));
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
    fn in_band_dvhe_needs_an_unambiguous_complete_sync_sample() {
        let config = complete(&mut record()).unwrap();
        let mut empty = record();
        empty.truncate(23);
        empty[22] = 0;
        let sets: Vec<_> = (32..=34)
            .map(|kind| prefixed(config.units(kind).next().unwrap()))
            .collect();
        let data = sets.concat();
        let get = |picture: &[u8]| vision::recover(&empty, picture, &Limits::default());
        let rebuilt = complete(&mut get(&data).unwrap()).unwrap();
        for kind in 32..=34 {
            assert_eq!(rebuilt.units(kind).next(), config.units(kind).next());
        }
        assert!(get(&sets[1..].concat()).is_err());
        assert!(get(&[sets[1].clone(), data.clone()].concat()).is_err());
        assert!(get(&[prefixed(&[38, 1, 0x80]), data.clone()].concat()).is_err());
        assert!(vision::recover(&record(), &data, &Limits::default()).is_err());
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
        sample(&mut data, &config, true, None).unwrap();
        assert_eq!(data, [sei, idr.clone()].concat());
        let mut changed = [vps, idr].concat();
        changed[6] ^= 1;
        assert!(sample(&mut changed, &config, true, None).is_err());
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
            assert!(sample(&mut bytes, &c, true, None).is_err());
        }
    }

    fn layer(unit: &[u8]) -> Vec<u8> {
        prefixed(&[&[0x7e, 1][..], unit].concat())
    }

    #[test]
    fn profile_7_preserves_both_layers_and_needs_an_independent_enhancement_picture() {
        // Borrow a valid RPU from the synthetic profile 7 fixture. Its own
        // dummy type 63 payload is deliberately not an HEVC access unit.
        let fixture = include_bytes!("../../tests/files/dolby-vision-7-mel.mp4");
        let movie = pieria_mp4::read(fixture.as_slice(), &Limits::default()).unwrap();
        let t = &movie.tracks[0];
        let frame = pieria_mp4::samples(&t.sample_tables)
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let start = frame.offset as usize;
        let data = &fixture[start..start + frame.size as usize];
        let rpu = prefixed(
            nal::length_prefixed(data, 4)
                .unwrap()
                .into_iter()
                .find(|u| u[0] == 124)
                .unwrap(),
        );

        let config = complete(&mut record()).unwrap();
        let base = prefixed(&[38, 1, 0xa0]);
        let sets: Vec<_> = (32..=34)
            .map(|kind| layer(config.units(kind).next().unwrap()))
            .collect();
        let mut wrong_vps = sets.clone();
        wrong_vps[0][8] ^= 0x10;
        let mut wrong_pps = sets.clone();
        wrong_pps[2] = layer(&[68, 1, 0xa0]); // PPS 0 names SPS 1.
        let sets = sets.concat();
        let slice = layer(&[38, 1, 0xa0]);
        let valid = [&base[..], &sets, &slice, &rpu].concat();
        let mut out = valid.clone();
        let check = |bytes: &mut Vec<u8>, profile| {
            sample(bytes, &config, true, Some(&mut vision::State::new(profile)))
        };
        check(&mut out, 7).unwrap();
        assert_eq!(out, valid);
        assert!(check(&mut out, 8).is_err());
        for mut invalid in [
            [&base[..], &base, &sets, &slice, &rpu].concat(),
            [&base[..], &wrong_vps.concat(), &slice, &rpu].concat(),
            [&base[..], &wrong_pps.concat(), &slice, &rpu].concat(),
            [&base[..], &sets, &layer(&[38, 1, 0x90]), &rpu].concat(),
            [&base[..], &rpu].concat(),
            [&base[..], &sets, &rpu].concat(),
            [&base[..], &slice, &rpu].concat(),
            [&base[..], &sets, &slice, &slice, &rpu].concat(),
            [&base[..], &sets, &layer(&[2, 1, 0x80]), &rpu].concat(),
            [&base[..], &sets, &layer(&[126, 1, 0x80]), &rpu].concat(),
            [&base[..], &sets, &layer(&[38, 1]), &rpu].concat(),
            [&base[..], &sets, &slice].concat(),
            [&base[..], &rpu, &sets, &slice].concat(),
        ] {
            assert!(check(&mut invalid, 7).is_err());
        }
    }

    /// The RPU of an MP4 fixture's first picture.
    fn first_rpu(file: &[u8]) -> Vec<u8> {
        let movie = pieria_mp4::read(file, &Limits::default()).unwrap();
        let data = vision::first(file, &movie.tracks[0], &Limits::default()).unwrap();
        let units = nal::length_prefixed(&data, 4).unwrap();
        units.into_iter().find(|u| u[0] == 124).unwrap().to_vec()
    }

    #[test]
    fn an_rpu_may_only_lean_on_one_sent_in_its_own_fragment() {
        use pieria_headers::dolby_vision::rpu::{Prediction, Rpu};
        let sent = first_rpu(include_bytes!("../../tests/files/dolby-vision-81.mp4"));
        let mut rpu = Rpu::parse(&nal::rbsp(&sent[2..]), None).unwrap();
        let Prediction::Sent(frame) = &rpu.prediction else {
            unreachable!()
        };
        let id = frame.vdr_rpu_id;
        let mut leaning = |id| {
            rpu.prediction = Prediction::Previous(id);
            let payload = nal::emulation_prevented(&rpu.write(None).unwrap());
            [&[124, 1][..], &payload].concat()
        };
        let (known, unknown) = (leaning(id), leaning(id + 1));
        // The first picture of a fragment, whatever an earlier fragment sent.
        assert!(vision::State::new(8).rpu(&known).is_err());
        let mut state = vision::State::new(8);
        state.rpu(&sent).unwrap();
        state.rpu(&known).unwrap();
        assert!(state.rpu(&unknown).is_err());
    }

    #[test]
    fn an_rpu_that_disagrees_with_the_record_about_the_enhancement_layer_is_refused() {
        let single = first_rpu(include_bytes!("../../tests/files/dolby-vision-81.mp4"));
        let dual = first_rpu(include_bytes!("../../tests/files/dolby-vision-7-mel.mp4"));
        assert!(vision::State::new(8).rpu(&single).is_ok());
        assert!(vision::State::new(7).rpu(&dual).is_ok());
        assert!(vision::State::new(7).rpu(&single).is_err());
        assert!(vision::State::new(8).rpu(&dual).is_err());
    }
}
