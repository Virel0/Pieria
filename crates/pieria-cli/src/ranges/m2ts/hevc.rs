//! Independently decodable hvc1 fragments from closed HEVC groups. The
//! initialization map and each cut use the same opening parameter sets.
use super::{Error, Limits, Sample, nal, unsupported};
use pieria_fmp4::{self as mp4, ExtraBox, SampleEntry, TrackSetup};
use pieria_headers::{config, hevc};
use pieria_probe::{Hdr, Video};

pub(super) fn accepts(v: &Video) -> bool {
    let Some(c) = v.colour else { return false };
    matches!(v.sample_aspect_ratio, None | Some((1, 1)))
        && c.full_range == Some(false)
        && c.primaries == c.matrix
        && matches!(
            (v.hdr, c.primaries, c.transfer, v.profile, v.bit_depth),
            (None, 1, 1, Some(1), Some(8))
                | (None, 1, 1, Some(2), Some(10))
                | (Some(Hdr::Pq), 9, 16, Some(2), Some(10))
                | (Some(Hdr::Hlg), 9, 18, Some(2), Some(10))
        )
}

// Only accept a single message with an explicit trailing stop bit. In
// particular do not mistake registered dynamic HDR data for static HDR.
fn static_boxes(units: &[&[u8]]) -> Result<Vec<ExtraBox>, Error> {
    if units.len() > 4 {
        return Err(unsupported());
    }
    let mut boxes: Vec<ExtraBox> = Vec::new();
    for unit in units {
        let raw = nal::rbsp(unit.strip_prefix(&[78, 1]).ok_or_else(unsupported)?);
        let Some((kind, mut rest)) = raw.split_first() else {
            return Err(unsupported());
        };
        let mut size = 0;
        loop {
            let (&n, tail) = rest.split_first().ok_or_else(unsupported)?;
            size += usize::from(n);
            rest = tail;
            if n != 255 {
                break;
            }
        }
        let (body, end) = rest.split_at_checked(size).ok_or_else(unsupported)?;
        if end != [128] {
            return Err(unsupported());
        }
        let kind = match (*kind, size) {
            (137, 24) => *b"mdcv",
            (144, 4) => *b"clli",
            (5, 16..) => continue, // unregistered user data, kept in the sample
            _ => return Err(unsupported()),
        };
        if boxes.iter().any(|b| b.kind == kind) {
            return Err(unsupported());
        }
        boxes.push(ExtraBox {
            kind,
            body: body.to_vec(),
        });
    }
    Ok(boxes)
}

// Keep the opening IDR's slice starts so a later missing or reordered
// slice cannot turn into a shorter sample. Tiled pictures can visit
// addresses out of raster order. Keep those on the single-slice path.
fn layout(
    slices: &[&[u8]],
    sps: &hevc::Sps,
    pps: &hevc::Pps,
    limits: &Limits,
) -> Result<Vec<u32>, Error> {
    let [_, later @ ..] = slices else {
        return Err(unsupported());
    };
    if slices.len() > 16 || (!later.is_empty() && pps.tiles.is_some()) {
        return Err(unsupported());
    }
    let mut starts = Vec::new();
    let mut last = 0;
    for unit in later {
        // Without an independent parent the parser refuses dependent segments.
        let h = hevc::parse_slice_header(unit, sps, pps, None, limits)?;
        if h.slice_segment_address <= last {
            return Err(unsupported());
        }
        last = h.slice_segment_address;
        starts.push(last);
    }
    Ok(starts)
}

fn same_picture(first: &hevc::SliceHeader, next: &hevc::SliceHeader) -> bool {
    !next.first_slice_segment_in_pic
        && next.nal == first.nal
        && next.no_output_of_prior_pics == first.no_output_of_prior_pics
        && next.slice_type == first.slice_type
        && next.pic_output_flag == first.pic_output_flag
        && next.slice_pic_order_cnt_lsb == first.slice_pic_order_cnt_lsb
        && next.short_term_ref_pic_set_sps_flag == first.short_term_ref_pic_set_sps_flag
        && next.short_term_ref_pic_set_idx == first.short_term_ref_pic_set_idx
        && next.short_term_ref_pic_set == first.short_term_ref_pic_set
        && next.num_long_term_sps == first.num_long_term_sps
        && next.long_term == first.long_term
        && next.slice_temporal_mvp_enabled == first.slice_temporal_mvp_enabled
}

pub(super) struct Config {
    sets: [Vec<u8>; 3],
    later_slices: Vec<u32>,
    sps: hevc::Sps,
    pps: hevc::Pps,
    metadata: Vec<ExtraBox>,
    transfer: u8,
    width: u16,
    height: u16,
    record: Vec<u8>,
}

impl Config {
    pub(super) fn new(data: &[u8], limits: &Limits) -> Result<Self, Error> {
        let units = nal::annex_b(data);
        let [_, v, s, p, body @ ..] = units.as_slice() else {
            return Err(unsupported());
        };
        if v.len() + s.len() + p.len() > 4096 {
            return Err(unsupported());
        }
        let vps = hevc::parse_video(v, limits)?;
        let sps = hevc::parse_sequence(s, limits)?;
        let pps = hevc::parse_picture(p, &sps)?;
        let info = hevc::parse_sps(s)?;
        let colour = info.colour.ok_or_else(unsupported)?;
        let prefix = body
            .iter()
            .take_while(|unit| unit.starts_with(&[78, 1]))
            .count();
        let (extra, slices) = body.split_at(prefix);
        let metadata = static_boxes(extra)?;
        let later_slices = layout(slices, &sps, &pps, limits)?;
        if vps.vps_video_parameter_set_id != sps.sps_video_parameter_set_id
            || vps.vps_max_layers_minus1 != 0
            || vps.vps_max_layer_id != 0
            || info.bit_depth_luma != info.bit_depth_chroma
            || !matches!(
                (
                    info.profile_idc,
                    info.bit_depth_luma,
                    colour.primaries,
                    colour.transfer
                ),
                (1, 8, 1, 1) | (2, 10, 1, 1) | (2, 10, 9, 16 | 18)
            )
            || info.chroma_format_idc != 1
            || info.interlaced_source
            || colour.full_range
            || colour.matrix != colour.primaries
            || (colour.transfer != 16 && !metadata.is_empty())
        {
            return Err(unsupported());
        }
        Ok(Self {
            later_slices,
            sets: [v.to_vec(), s.to_vec(), p.to_vec()],
            sps,
            pps,
            metadata,
            transfer: colour.transfer,
            width: info.width.try_into().map_err(|_| unsupported())?,
            height: info.height.try_into().map_err(|_| unsupported())?,
            record: config::write_hevc_config(v, s, p, limits)?,
        })
    }

    pub(super) fn picture(&self, data: &[u8], limits: &Limits) -> Result<(bool, Vec<u8>), Error> {
        let units = nal::annex_b(data);
        let [aud, rest @ ..] = units.as_slice() else {
            return Err(unsupported());
        };
        if !data.starts_with(&[0, 0, 0, 1]) || !matches!(*aud, [70, 1, 16 | 48 | 80]) {
            return Err(unsupported());
        }
        let (body, slices) = rest.split_at(rest.len().saturating_sub(1 + self.later_slices.len()));
        let [slice, later @ ..] = slices else {
            return Err(unsupported());
        };
        let header = hevc::parse_slice_header(slice, &self.sps, &self.pps, None, limits)?;
        let idr = header.nal.is_idr();
        if later.len() != self.later_slices.len()
            || header.data_offset >= slice.len() as u64
            || !header.first_slice_segment_in_pic
            || !header.pic_output_flag
            || header.slice_pic_parameter_set_id != self.pps.pps_pic_parameter_set_id
            || !matches!(header.nal.nal_unit_type, 0 | 1 | 19 | 20)
            || (idr && header.slice_type != hevc::SliceType::I)
        {
            return Err(unsupported());
        }
        for (unit, &address) in later.iter().zip(&self.later_slices) {
            let next = hevc::parse_slice_header(unit, &self.sps, &self.pps, None, limits)?;
            if next.data_offset >= unit.len() as u64
                || next.slice_segment_address != address
                || !same_picture(&header, &next)
            {
                return Err(unsupported());
            }
        }
        let extra = if idr {
            let [v, s, p, extra @ ..] = body else {
                return Err(unsupported());
            };
            if self.sets.each_ref().map(Vec::as_slice) != [*v, *s, *p]
                || static_boxes(extra)? != self.metadata
            {
                return Err(unsupported());
            }
            extra
        } else if body.is_empty() {
            body
        } else {
            return Err(unsupported());
        };
        let mut frame = Vec::new();
        for unit in extra.iter().chain(slices) {
            frame.extend_from_slice(
                &u32::try_from(unit.len())
                    .map_err(|_| unsupported())?
                    .to_be_bytes(),
            );
            frame.extend_from_slice(unit);
        }
        Ok((idr, frame))
    }

    pub(super) fn init(mut self, channels: u8) -> Result<Vec<u8>, Error> {
        let mut colr = b"nclx".to_vec();
        let code = if self.transfer == 1 { 1 } else { 9 };
        colr.extend_from_slice(&[0, code, 0, self.transfer, 0, code, 0]);
        self.metadata.push(ExtraBox {
            kind: *b"colr",
            body: colr,
        });
        let video = TrackSetup {
            id: 1,
            timescale: 90000,
            language: None,
            entry: SampleEntry::Video {
                width: self.width,
                height: self.height,
                codec: mp4::VideoCodec::Hevc {
                    config: self.record,
                    dolby_vision: None,
                },
            },
            extra: self.metadata,
        };
        let asc = [0x11, 0x80 | (channels << 3)];
        let esds = mp4::setup::esds(2, mp4::setup::object_type::AAC, 0, 0, Some(&asc))?;
        let audio = TrackSetup {
            id: 2,
            timescale: 48000,
            language: None,
            entry: SampleEntry::Audio {
                sample_rate: 48000,
                channels: u16::from(channels),
                sample_size: 16,
                codec: mp4::AudioCodec::Mp4a { esds },
            },
            extra: vec![],
        };
        mp4::init_segment(&[video, audio])
    }
}

// Use the original decode phase through a fractional-rate GOP boundary.
// As with the other host fragments, move both tracks forward ten seconds.
pub(super) fn fragment(
    samples: &[Sample],
    sequence: u32,
    start: i64,
    end: i64,
    next_dts: i64,
) -> Result<Vec<u8>, Error> {
    let mut runs = Vec::new();
    let mut tracks = [Vec::new(), Vec::new()];
    for (stream, frames) in tracks.iter_mut().enumerate() {
        let mut track = samples
            .iter()
            .filter(|s| s.stream == stream && (start..end).contains(&s.pts))
            .peekable();
        let base = track.peek().ok_or_else(unsupported)?.dts + 900_000;
        let base_decode_time = u64::try_from(if stream == 0 {
            base
        } else {
            (base * 8 + 7) / 15
        })
        .map_err(|_| unsupported())?;
        while let Some(s) = track.next() {
            if stream == 0 && s.keyframe != frames.is_empty() {
                return Err(unsupported());
            }
            let duration = if stream == 0 {
                track.peek().map_or(next_dts, |n| n.dts) - s.dts
            } else {
                1024
            };
            frames.push(mp4::Sample {
                data: &s.data,
                duration: duration.try_into().map_err(|_| unsupported())?,
                composition_offset: (s.pts - s.dts).try_into().map_err(|_| unsupported())?,
                sync: s.keyframe,
            });
        }
        runs.push(mp4::TrackRun {
            track_id: if stream == 0 { 1 } else { 2 },
            base_decode_time,
            samples: frames,
        });
    }
    let data = mp4::fragment(sequence, &runs)?;
    if data.len() > 16 * 1024 * 1024 {
        return Err(unsupported());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A black 64x64 Main 10 picture encoded with closed groups and
    // repeated HDR10 mastering and light-level messages.
    const IDR: &[u8] = &[
        0, 0, 0, 1, 70, 1, 16, 0, 0, 0, 1, 64, 1, 12, 1, 255, 255, 2, 32, 0, 0, 3, 0, 144, 0, 0, 3,
        0, 0, 3, 0, 30, 186, 2, 64, 0, 0, 0, 1, 66, 1, 1, 2, 32, 0, 0, 3, 0, 144, 0, 0, 3, 0, 0, 3,
        0, 30, 160, 32, 129, 4, 217, 110, 146, 147, 11, 192, 90, 132, 136, 4, 130, 0, 0, 3, 0, 2,
        0, 0, 3, 0, 50, 16, 0, 0, 0, 1, 68, 1, 192, 115, 192, 137, 0, 0, 1, 78, 1, 144, 4, 3, 232,
        1, 144, 128, 0, 0, 1, 78, 1, 137, 24, 51, 194, 134, 196, 29, 76, 11, 184, 132, 208, 62,
        128, 61, 19, 64, 66, 0, 152, 150, 128, 0, 0, 3, 0, 50, 128, 0, 0, 1, 40, 1, 172, 118, 7,
        31, 255, 196, 50, 90, 145, 192,
    ];
    const PREDICTED: &[u8] = &[
        0, 0, 0, 1, 70, 1, 48, 0, 0, 1, 2, 1, 208, 9, 120, 131, 176, 160, 152,
    ];

    #[test]
    fn initialization_map_keeps_each_fixed_adts_layout() {
        let limits = Limits::default();
        for channels in 1..=6 {
            let map = Config::new(IDR, &limits).unwrap().init(channels).unwrap();
            let report = pieria_probe::probe(&map, &limits).unwrap();
            let [_, sound] = report.streams.as_slice() else {
                panic!()
            };
            let pieria_probe::Details::Audio(audio) = &sound.details else {
                panic!()
            };
            assert_eq!(sound.codec, pieria_probe::Codec::Aac);
            assert_eq!(audio.sample_rate, Some(48_000));
            // The map alone cannot rule out implicit stereo expansion
            // of a mono core. Inspect the encoded layout itself.
            let movie = pieria_mp4::read(&map, &limits).unwrap();
            let [_, sound] = movie.tracks.as_slice() else {
                panic!()
            };
            let [entry] = sound.entries.as_slice() else {
                panic!()
            };
            let config = pieria_headers::esds::parse_esds(entry.atom(b"esds").unwrap()).unwrap();
            assert_eq!(
                config.decoder_specific_info.unwrap(),
                [0x11, 0x80 | (channels << 3)]
            );
            assert_eq!(audio.speakers, pieria_probe::speakers::from_aac(channels));
        }
    }

    #[test]
    fn hdr10_map_and_samples_keep_the_signalling() {
        let limits = Limits::default();
        let c = Config::new(IDR, &limits).unwrap();
        let (key, frame) = c.picture(IDR, &limits).unwrap();
        assert!(key);
        let units = nal::annex_b(IDR);
        assert_eq!(nal::length_prefixed(&frame, 4).unwrap(), &units[4..]);
        assert!(!c.picture(PREDICTED, &limits).unwrap().0);
        let map = c.init(2).unwrap();
        for marker in [
            b"hvc1".as_slice(),
            b"hvcC",
            b"nclx\0\x09\0\x10\0\x09\0",
            b"clli\x03\xe8\x01\x90",
            b"mdcv\x33\xc2\x86\xc4",
            b"mp4a",
        ] {
            assert!(map.windows(marker.len()).any(|w| w == marker));
        }
    }

    #[test]
    fn changed_sets_dynamic_metadata_and_non_idr_entry_points_are_refused() {
        let limits = Limits::default();
        let c = Config::new(IDR, &limits).unwrap();
        for (pattern, change) in [
            (&[68, 1, 192, 115][..], 114),       // changed PPS
            (&[78, 1, 144, 4, 3, 232][..], 231), // changed peak
            (&[78, 1, 144][..], 4),              // registered payload
            (&[78, 1, 137][..], 144),            // bad CLL length
            (&[40, 1, 172][..], 44),             // not a first slice
            (&[0, 0, 1, 40][..], 42),            // CRA
            (&[0, 0, 1, 78][..], 124),           // Dolby Vision RPU
            (&[0, 0, 1, 40, 1][..], 9),          // another layer
        ] {
            let mut changed = IDR.to_vec();
            let at = changed
                .windows(pattern.len())
                .position(|p| p == pattern)
                .unwrap();
            changed[at + pattern.len() - 1] = change;
            assert!(c.picture(&changed, &limits).is_err(), "{pattern:?}");
        }
        assert!(static_boxes(&[&[78, 1, 144, 4, 0, 9, 0, 9, 4, 1, 42, 128]]).is_err());
        assert!(static_boxes(&[&[78, 1, 137, 255]]).is_err());
        assert!(static_boxes(&[&[78, 1, 144, 4, 3, 232, 1, 144, 128][..]; 2]).is_err());
    }
}

#[cfg(test)]
mod slices;
