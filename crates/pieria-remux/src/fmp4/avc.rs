//! Host AVC copies with side and rear AAC pairs. Configuration 12 needs
//! a full AudioSpecificConfig, which the usual ADTS transport cannot carry.

use pieria_core::{Error, Limits, Source};
use pieria_fmp4::{SampleEntry, VideoCodec};
use pieria_headers::{config, h264, nal};
use pieria_probe::{Codec, Details};

use super::{Fmp4, Streams, colour, unsupported};
use crate::{Chunk, File, HostAac, Tracks};

/// A stateless avc1 fragment with externally encoded 7.1 AAC LC audio.
pub struct AvcFragment {
    mux: Fmp4,
    headers: Box<Headers>,
}

struct Headers {
    config: config::AvcConfig,
    sps: h264::Sps,
    pps: h264::Pps,
    limits: Limits,
}

impl AvcFragment {
    /// Use the indexed Matroska or MP4 video and a separately verified eight-speaker
    /// track. As for HEVC, reserve ten seconds for leading decode times.
    pub fn new<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        limits: &Limits,
        language: Option<&str>,
    ) -> Result<Self, Error> {
        let invalid = || unsupported("an unconfigured, layered or unsupported AVC selection");
        let Details::Video(v) = &streams.video.details else {
            return Err(invalid());
        };
        if streams.video.codec != Codec::H264
            || streams.video.id != tracks.video
            || streams.audio.is_some()
            || tracks.audio.is_some()
            || streams.dolby_vision
            || streams.dolby_vision_to_81
            || v.dolby_vision.is_some()
            || v.hdr.is_some()
            || v.parameter_sets_in_stream_only
        {
            return Err(invalid());
        }
        let mut mux = Fmp4::new(source, file, tracks, streams, 10_000_000_000, limits)?;
        let video = mux.tracks.first_mut().ok_or_else(invalid)?;
        video.extra = match file {
            File::Matroska(mkv) => {
                let track = mkv
                    .tracks
                    .iter()
                    .find(|t| t.number == tracks.video)
                    .ok_or_else(invalid)?;
                if !track.block_additions.is_empty() || track.max_block_addition_id != 0 {
                    return Err(invalid());
                }
                colour::matroska(track.video.as_ref().and_then(|v| v.colour), v.colour)?
            }
            File::Mp4(movie) => {
                let track = pieria_probe::avc_mp4_track(movie, tracks.video, limits)?;
                // The output uses the identity transform. Never silently
                // turn a portrait or mirrored picture into a different one.
                let rotation = pieria_mp4::displayed(source, limits)?
                    .into_iter()
                    .find(|m| m.track == track.id)
                    .and_then(|m| m.rotation());
                if rotation != Some(0) {
                    return Err(invalid());
                }
                colour::mp4(track.entries.first().ok_or_else(invalid)?, v.colour)?
            }
            File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => return Err(invalid()),
        };
        let SampleEntry::Video {
            codec: VideoCodec::Avc { config },
            ..
        } = &video.entry
        else {
            return Err(invalid());
        };
        let config = config::parse_avc_config(config)?;
        let ([seq], [pic]) = (config.sps.as_slice(), config.pps.as_slice()) else {
            return Err(invalid());
        };
        let sps = h264::parse_sequence(seq, limits)?;
        let pps = h264::parse_picture(pic, &sps, limits)?;
        if pps.seq_parameter_set_id != sps.seq_parameter_set_id
            || sps.cropped_size() != (v.width, v.height)
            || !sps.frame_mbs_only
            || sps.chroma_format_idc != 1
            || sps.bit_depth_luma_minus8 != 0
            || sps.bit_depth_chroma_minus8 != 0
            || config.profile_idc != sps.profile_idc
            || config.level_idc != sps.level_idc
        {
            return Err(invalid());
        }
        mux.add_host_aac(language, HostAac::Surround71)?;
        Ok(Self {
            mux,
            headers: Box::new(Headers {
                config,
                sps,
                pps,
                limits: *limits,
            }),
        })
    }

    /// The common avc1 and mp4a map, independent of the requested interval.
    pub fn init(&self) -> Result<Vec<u8>, Error> {
        self.mux.init()
    }

    /// Start on an IDR and take 48 kHz audio ticks and a one-based sequence.
    pub fn fragment(mut self, mut chunk: Chunk, sequence: u32) -> Result<Vec<u8>, Error> {
        if sequence == 0
            || !chunk.video.first().is_some_and(|v| v.keyframe)
            || chunk.audio.is_empty()
        {
            return Err(unsupported("an incomplete AVC interval"));
        }
        for (index, frame) in chunk.video.iter_mut().enumerate() {
            self.headers
                .sample(&mut frame.data, frame.keyframe, index == 0)?;
            frame.keyframe = index == 0;
        }
        self.mux.sequence = sequence;
        self.mux.fragment(&chunk)?;
        Ok(self.mux.out)
    }
}

impl Headers {
    // avc1 stores parameter sets in the map. Keep the coded picture bytes
    // intact and strip only byte-identical repetitions of those sets.
    fn sample(&self, data: &mut Vec<u8>, key: bool, entry: bool) -> Result<(), Error> {
        let invalid = || unsupported("a changing or invalid AVC access unit");
        let size = self.config.nal_length_size;
        let mut previous: Option<h264::SliceHeader> = None;
        let mut at = 0;
        let mut output = None;
        for unit in nal::length_prefixed(data, size)? {
            let end = at + usize::from(size) + unit.len();
            let header = *unit.first().filter(|h| **h < 128).ok_or_else(invalid)?;
            match header & 31 {
                1 | 5 => {
                    let slice = h264::parse_slice_header(unit, &self.sps, &self.pps, &self.limits)?;
                    if slice.pic_parameter_set_id != self.pps.pic_parameter_set_id
                        // The first picture must reset all references. A later
                        // cued I picture can retain earlier references for
                        // following B pictures within the same fragment.
                        || (entry && !slice.idr)
                        || (slice.idr && !key)
                        || (key && slice.kind() != h264::SliceKind::I)
                        || previous
                            .as_ref()
                            .map_or(slice.first_mb_in_slice != 0, |prev| {
                                prev.first_mb_in_slice >= slice.first_mb_in_slice
                                    || prev.idr != slice.idr
                                    || prev.frame_num != slice.frame_num
                                    || prev.idr_pic_id != slice.idr_pic_id
                                    || prev.pic_order_cnt_lsb != slice.pic_order_cnt_lsb
                                    || prev.delta_pic_order_cnt != slice.delta_pic_order_cnt
                            })
                    {
                        return Err(invalid());
                    }
                    previous = Some(slice);
                }
                7 | 8 => {
                    let sets = if header & 31 == 7 {
                        &self.config.sps
                    } else {
                        &self.config.pps
                    };
                    if sets.first().map(Vec::as_slice) != Some(unit) {
                        return Err(invalid());
                    }
                    if output.is_none() {
                        output = Some(data.get(..at).ok_or_else(invalid)?.to_vec());
                    }
                    at = end;
                    continue;
                }
                6 | 9 | 12 => (),
                _ => return Err(invalid()),
            }
            if let Some(bytes) = &mut output {
                bytes.extend_from_slice(data.get(at..end).ok_or_else(invalid)?);
            }
            at = end;
        }
        if previous.is_none() {
            return Err(invalid());
        }
        if let Some(bytes) = output {
            *data = bytes;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::ControlFlow;

    /// The checks for the AVC test clip, whose lengths take four bytes, and its samples.
    fn clip() -> (Headers, Vec<Vec<u8>>) {
        let file = include_bytes!("../../../pieria-mkv/tests/files/h264-aac-srt.mkv").as_slice();
        let limits = Limits::default();
        let mkv = pieria_mkv::read(file, &limits).unwrap();
        let track = &mkv.tracks[0];
        let config = config::parse_avc_config(&track.codec_private).unwrap();
        let sps = h264::parse_sequence(&config.sps[0], &limits).unwrap();
        let pps = h264::parse_picture(&config.pps[0], &sps, &limits).unwrap();
        let mut samples = Vec::new();
        pieria_mkv::each_frame(file, &mkv, &[track.number], None, &limits, |frame| {
            samples.push(frame.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        let headers = Headers {
            config,
            sps,
            pps,
            limits,
        };
        (headers, samples)
    }

    fn prefixed(unit: &[u8]) -> Vec<u8> {
        [(unit.len() as u32).to_be_bytes().as_slice(), unit].concat()
    }

    #[test]
    fn a_whole_picture_marked_as_a_keyframe_must_be_an_idr() {
        // Both samples are intact, so only their marks can be what is refused.
        let (headers, samples) = clip();
        for (n, idr) in [(0, true), (1, false)] {
            let mut data = samples[n].clone();
            headers.sample(&mut data, idr, idr).unwrap();
            assert_eq!(data, samples[n]);
            assert!(
                headers.sample(&mut data, !idr, false).is_err(),
                "sample {n}"
            );
        }
    }

    #[test]
    fn repeated_parameter_sets_leave_and_nothing_else_does() {
        let (headers, samples) = clip();
        let (sps, pps) = (&headers.config.sps[0], &headers.config.pps[0]);
        let delimiter = prefixed(&[9, 0x10]);
        let sample = |sets: &[&[u8]]| {
            let sets: Vec<u8> = sets.iter().flat_map(|s: &&[u8]| prefixed(s)).collect();
            [delimiter.as_slice(), &sets, &samples[0]].concat()
        };
        let mut data = sample(&[sps, pps, sps, pps]);
        headers.sample(&mut data, true, true).unwrap();
        assert_eq!(data, sample(&[]));
        for n in 0..2 {
            let mut sets = [sps.clone(), pps.clone()];
            *sets[n].last_mut().unwrap() ^= 0x40;
            let mut data = sample(&[&sets[0], &sets[1]]);
            assert!(headers.sample(&mut data, true, true).is_err(), "set {n}");
        }
    }
}
