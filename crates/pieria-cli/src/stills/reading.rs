//! A file's video stream read a coded frame at a time, in decode order, with each frame's
//! presentation time in nanoseconds on the file's timeline and whether it's a keyframe: from
//! Matroska, MP4, AVI ([`avi`]), or a transport or program stream, from the start or from a keyframe at or before a time.

use std::cell::Cell;
use std::fs::File;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits};
use pieria_mkv::Matroska;
use pieria_mp4::Movie;
use pieria_probe::{Container, Details, Stream};
use pieria_remux::{Elementary, Shown, ShownOrder};
use pieria_scale::Turn;
use pieria_ts::TransportStream;
use pieria_ts::ps::{Picture, ProgramStream, each_picture, each_picture_from};

use crate::gpu_decode::cpu::deep;
use crate::transcode::turning::{sides, turn};
use crate::{Failure, failure, open};

mod avi;

use avi::AviVideo;

/// The codecs stills are decoded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Codec {
    H264,
    H265,
    Av1,
    Vp8,
    Vp9,
    Mpeg2,
    Mpeg4,
}

/// One coded frame, as the container stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Coded {
    /// When it's shown, in nanoseconds on the file's timeline, where the container says.
    pub(crate) pts_ns: Option<i64>,
    /// Whether decoding can start at it.
    pub(crate) keyframe: bool,
    pub(crate) data: Vec<u8>,
}

/// The file's container, read.
enum Kind {
    Matroska(Box<Matroska>),
    /// The movie, and the video track's edit list shift in its ticks.
    Mp4(Box<Movie>, i64),
    Avi(Box<AviVideo>),
    /// The stream, the video's PID, and its first presentation time in 90 kHz ticks.
    Ts(Box<TransportStream>, u16, u64),
    /// The stream, and the video's number in it.
    Ps(Box<ProgramStream>, u16),
}

/// A file opened for its video stream's frames.
pub(crate) struct Opened {
    file: File,
    kind: Kind,
    pub(crate) codec: Codec,
    pub(crate) stream: Stream,
    /// The file's start: its earliest presentation time over every stream, as the probe gives
    /// it, which ffmpeg's `-ss` counts from.
    pub(crate) start_ns: i64,
    /// Where ffmpeg's times start for this stream without `-ss`: the file's start, but in a
    /// transport or program stream the video stream's own first presentation time
    /// (`docs/observations/stills.md`).
    pub(crate) origin_ns: i64,
    /// The width and height of the pictures as they're shown, once turned by `turn`.
    pub(crate) size: (u32, u32),
    /// How they're turned to be shown, if they are.
    pub(crate) turn: Option<Turn>,
    /// One frame's duration, from the stream's frame rate (or 1/25 s where it gives none).
    pub(crate) frame_ns: i64,
    /// Whether samples use the full range.
    pub(crate) full_range: bool,
    /// The colour matrix the probe found (ITU-T H.273's numbers), if any.
    pub(crate) matrix: Option<u8>,
    /// For all but MPEG-2 from Matroska, MP4 or AVI: their units as the decoder takes them.
    pub(crate) elementary: Option<Elementary>,
    /// For H.265 from Matroska or MP4, the highest temporal sub-layer the sequence parameter
    /// sets in its configuration allow (the largest `sps_max_sub_layers_minus1`); none where
    /// one doesn't read.
    pub(crate) hevc_top_layer: Option<u8>,
    /// Whether it is H.264 of a kind only the processor decodes
    /// ([`crate::gpu_decode::cpu::deep`]).
    pub(crate) deep: bool,
    /// Whether nothing asks for the pictures' chroma, which a decoder may then leave out.
    pub(crate) luma_only: bool,
}

/// The transport stream types of MPEG-1, MPEG-2, H.264 and H.265 video (H.222.0, table 2-34).
const TS_TYPES: [(u8, Codec); 4] = [
    (0x01, Codec::Mpeg2),
    (0x02, Codec::Mpeg2),
    (0x1B, Codec::H264),
    (0x24, Codec::H265),
];

/// The codec of stills from video the probe names `named`; others are refused (status 4).
fn codec(named: &pieria_probe::Codec) -> Result<Codec, Failure> {
    Ok(match named {
        pieria_probe::Codec::H264 => Codec::H264,
        pieria_probe::Codec::Hevc => Codec::H265,
        pieria_probe::Codec::Av1 => Codec::Av1,
        pieria_probe::Codec::Vp8 => Codec::Vp8,
        pieria_probe::Codec::Vp9 => Codec::Vp9,
        // One decoder takes both.
        pieria_probe::Codec::Mpeg1Video | pieria_probe::Codec::Mpeg2Video => Codec::Mpeg2,
        pieria_probe::Codec::Mpeg4Part2 => Codec::Mpeg4,
        _ => {
            return Err(Failure::new(
                4,
                "stills come from H.264, H.265, AV1, VP8, VP9, MPEG-1, MPEG-2 and MPEG-4 Part 2 video",
            ));
        }
    })
}

/// Opens the file named `path` for its video stream at `wanted` in the probe's report, or its
/// first. Refused (status 4): a stream that isn't video, a codec stills aren't decoded from,
/// and a container other than Matroska, MP4, AVI, or a transport or program stream.
pub(crate) fn open_video(
    path: &std::ffi::OsString,
    wanted: Option<usize>,
    limits: &Limits,
) -> Result<Opened, Failure> {
    let file = open(path)?;
    let report = pieria_probe::probe(&file, limits).map_err(failure)?;
    let is_video = |s: &&Stream| matches!(s.details, Details::Video(_));
    let stream = match wanted {
        Some(i) => report.streams.get(i).filter(is_video),
        None => report.streams.iter().find(is_video),
    }
    .cloned()
    .ok_or(Failure::new(4, "the file has no such video stream"))?;
    let Details::Video(video) = &stream.details else {
        return Err(Failure::new(4, "the file has no such video stream"));
    };
    let codec = codec(&stream.codec)?;
    let turn = turn(video)?;
    let start_ns = report.start_ns.unwrap_or(0);
    let (kind, origin_ns) = match report.container {
        Container::Matroska | Container::WebM => {
            let mkv = pieria_mkv::read(&file, limits).map_err(failure)?;
            (Kind::Matroska(Box::new(mkv)), start_ns)
        }
        Container::Mp4 | Container::QuickTime => {
            let movie = pieria_mp4::read(&file, limits).map_err(failure)?;
            let track = movie.tracks.iter().find(|t| u64::from(t.id) == stream.id);
            let track = track.ok_or(Failure::new(5, "the movie has no such track"))?;
            let shift = pieria_remux::edit_shift(&movie, track).map_err(failure)?;
            (Kind::Mp4(Box::new(movie), shift), start_ns)
        }
        Container::Avi => {
            let avi = AviVideo::read(&file, stream.id, limits).map_err(failure)?;
            (Kind::Avi(Box::new(avi)), start_ns)
        }
        Container::MpegTs => {
            let ts = pieria_ts::read(&file, limits).map_err(failure)?;
            let (pid, first) = ts_video(&ts, stream.id)?;
            (Kind::Ts(Box::new(ts), pid, first), ticks_ns(first))
        }
        Container::MpegPs => {
            let ps = pieria_ts::ps::read(&file, limits).map_err(failure)?;
            let (id, first_ns) = ps_video(&ps, codec, stream.id)?;
            (Kind::Ps(Box::new(ps), id), first_ns)
        }
        _ => {
            return Err(Failure::new(
                4,
                "stills come from Matroska, MP4, AVI, transport and program streams",
            ));
        }
    };
    let elementary = match (&kind, codec) {
        (_, Codec::Mpeg2) | (Kind::Ts(..) | Kind::Ps(..), _) => None,
        (Kind::Matroska(mkv), _) => Some(pieria_remux::File::Matroska(mkv)),
        (Kind::Mp4(movie, _), _) => Some(pieria_remux::File::Mp4(movie)),
        (Kind::Avi(avi), _) => Some(avi.file()),
    }
    .map(|f| Elementary::read(&file, &f, &stream, limits))
    .transpose()
    .map_err(failure)?;
    if codec == Codec::Mpeg2 && matches!(kind, Kind::Mp4(..) | Kind::Avi(_)) {
        return Err(Failure::new(
            4,
            "stills come from MPEG-1 and MPEG-2 in Matroska, transport and program streams",
        ));
    }
    let hevc_top_layer = elementary
        .as_ref()
        .filter(|_| codec == Codec::H265)
        .and_then(|e| top_layer(e, limits));
    let frame_ns = video
        .frame_rate
        .filter(|&(n, d)| n > 0 && d > 0)
        .map_or(40_000_000, |(n, d)| {
            i64::try_from(d * 1_000_000_000 / n).unwrap_or(40_000_000)
        });
    let deep = codec == Codec::H264 && deep::probed(video);
    let colour = own_colour(&kind, codec, &stream, video);
    Ok(Opened {
        file,
        kind,
        codec,
        size: sides(turn, [video.width, video.height]).into(),
        turn,
        full_range: colour.as_ref().and_then(|c| c.full_range).unwrap_or(false),
        matrix: colour.as_ref().map(|c| c.matrix),
        stream,
        start_ns,
        origin_ns,
        frame_ns,
        elementary,
        hevc_top_layer,
        deep,
        luma_only: false,
    })
}

/// The colour description stills are made with: the probe's, but for VP9 the container's own.
/// The probe's takes VP9's matrix and range from its first frame, and making stills with what
/// VP9's frames say is a change of behaviour not yet decided.
fn own_colour(
    kind: &Kind,
    codec: Codec,
    stream: &Stream,
    video: &pieria_probe::Video,
) -> Option<pieria_probe::Colour> {
    let file = match kind {
        _ if codec != Codec::Vp9 => return video.colour,
        Kind::Matroska(mkv) => pieria_remux::File::Matroska(mkv),
        Kind::Mp4(movie, _) => pieria_remux::File::Mp4(movie),
        Kind::Avi(_) | Kind::Ts(..) | Kind::Ps(..) => return video.colour,
    };
    crate::gpu_decode::process::Container::of(&file, stream.id).colour
}

/// The highest temporal sub-layer the H.265 sequence parameter sets of `e`'s configuration
/// allow, if it has any and every one reads.
fn top_layer(e: &Elementary, limits: &Limits) -> Option<u8> {
    most_sub_layers(e.config().iter().map(Vec::as_slice), limits)
}

/// The largest `sps_max_sub_layers_minus1` of the H.265 sequence parameter sets among `units`:
/// none where there are none, or one doesn't read.
pub(crate) fn most_sub_layers<'a>(
    units: impl Iterator<Item = &'a [u8]>,
    limits: &Limits,
) -> Option<u8> {
    let layers: Option<Vec<u8>> = units
        .filter(|u| hevc_type(u) == Some(HEVC_SPS))
        .map(|sps| sub_layers(sps, limits))
        .collect();
    layers?.into_iter().max()
}

/// The `sps_max_sub_layers_minus1` of the H.265 sequence parameter set `sps`, if it reads.
pub(crate) fn sub_layers(sps: &[u8], limits: &Limits) -> Option<u8> {
    pieria_headers::hevc::parse_sequence(sps, limits)
        .ok()
        .map(|s| s.sps_max_sub_layers_minus1)
}

/// The NAL unit type of an H.265 unit, from its header's first byte.
pub(crate) fn hevc_type(unit: &[u8]) -> Option<u8> {
    unit.first().map(|&h| (h >> 1) & 0x3F)
}

/// H.265's NAL unit type for a sequence parameter set (ITU-T H.265, table 7-1).
pub(crate) const HEVC_SPS: u8 = 33;

/// A transport stream's video stream `id`: its PID and first presentation time in 90 kHz
/// ticks. Refused (status 4): a stream of another type than MPEG-2, H.264 or H.265 video.
fn ts_video(ts: &TransportStream, id: u64) -> Result<(u16, u64), Failure> {
    let pid = u16::try_from(id).map_err(|_| Failure::new(5, "a PID out of range"))?;
    let first = ts
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .find(|s| s.pid == pid && TS_TYPES.iter().any(|t| t.0 == s.stream_type))
        .ok_or(Failure::new(
            4,
            "stills come from MPEG-1, MPEG-2, H.264 and H.265 in a transport stream",
        ))?
        .first_pts
        .unwrap_or(0);
    Ok((pid, first))
}

/// A program stream's video stream `id` of `codec`: its number, and its first presentation time
/// in nanoseconds. Refused (status 4): a codec other than MPEG-1 and MPEG-2.
fn ps_video(ps: &ProgramStream, codec: Codec, id: u64) -> Result<(u16, i64), Failure> {
    if codec != Codec::Mpeg2 {
        return Err(Failure::new(
            4,
            "stills come from MPEG-1 and MPEG-2 alone in a program stream",
        ));
    }
    let id = u16::try_from(id).map_err(|_| Failure::new(5, "a stream number out of range"))?;
    let stream = ps.streams.iter().find(|s| s.id == id);
    let first = stream.and_then(|s| s.first_pts).unwrap_or(0);
    Ok((id, scaled_ns(first, (1, 90_000))))
}

/// 90 kHz ticks in nanoseconds.
fn ticks_ns(ticks: u64) -> i64 {
    i64::try_from(u128::from(ticks) * 1_000_000_000 / 90_000).unwrap_or(i64::MAX)
}

/// `n` ticks of `num / den` seconds each, in nanoseconds.
fn scaled_ns(n: i64, (num, den): (u64, u64)) -> i64 {
    let ns = i128::from(n) * i128::from(num) * 1_000_000_000 / i128::from(den.max(1));
    i64::try_from(ns).unwrap_or(if ns < 0 { i64::MIN } else { i64::MAX })
}

impl Opened {
    /// The data to give an MPEG-2 decoder before the first frame: Matroska's CodecPrivate,
    /// which holds the sequence header.
    pub(crate) fn mpeg2_header(&self) -> Vec<u8> {
        match &self.kind {
            Kind::Matroska(mkv) => mkv
                .tracks
                .iter()
                .find(|t| t.number == self.stream.id)
                .map(|t| t.codec_private.clone())
                .unwrap_or_default(),
            Kind::Mp4(..) | Kind::Avi(_) | Kind::Ts(..) | Kind::Ps(..) => Vec::new(),
        }
    }

    /// Calls `each` with every frame, in decode order, from the file's start or, with `from_ns`,
    /// from a keyframe the index places at or before that time (Matroska's cues, MP4's sync
    /// samples, AVI's marked frames; a program stream's clock stands in for one, and a transport stream has none and
    /// is read from its start), until the file ends
    /// or `each` says to stop.
    pub(crate) fn each_frame(
        &self,
        from_ns: Option<i64>,
        limits: &Limits,
        each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Failure> {
        match &self.kind {
            Kind::Matroska(mkv) => self.matroska(mkv, from_ns, limits, each),
            Kind::Mp4(movie, shift) => self.mp4(movie, *shift, from_ns, limits, each),
            Kind::Avi(avi) => avi.each_frame(&self.file, from_ns, limits, each),
            Kind::Ts(ts, pid, first) => self.ts(ts, *pid, *first, limits, each),
            Kind::Ps(ps, id) => self.ps(ps, *id, from_ns, limits, each),
        }
        .map_err(failure)
    }

    fn matroska(
        &self,
        mkv: &Matroska,
        from_ns: Option<i64>,
        limits: &Limits,
        each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let scale = mkv.info.timestamp_scale.max(1);
        let id = self.stream.id;
        let from = match from_ns {
            Some(target) => pieria_mkv::read_cues(&self.file, mkv, limits)?
                .iter()
                .filter(|c| c.track == id)
                .filter(|c| {
                    scaled_ns(
                        i64::try_from(c.time).unwrap_or(i64::MAX),
                        (scale, 1_000_000_000),
                    ) <= target
                })
                .map(|c| c.cluster_at)
                .max(),
            None => None,
        };
        let mut order = ShownOrder::new(mkv.tracks.iter().find(|t| t.number == id));
        let stopped = Cell::new(false);
        let mut hand = |shown: Vec<Shown>| {
            for f in shown {
                let coded = Coded {
                    pts_ns: Some(scaled_ns(f.pts, (scale, 1_000_000_000))),
                    keyframe: f.keyframe,
                    data: f.data,
                };
                if each(coded)?.is_break() {
                    stopped.set(true);
                    return Ok(ControlFlow::Break(()));
                }
            }
            Ok(ControlFlow::Continue(()))
        };
        pieria_mkv::each_frame(&self.file, mkv, &[id], from, limits, |f| {
            hand(order.take(Shown {
                pts: f.timestamp,
                keyframe: f.keyframe,
                data: f.data,
            }))
        })?;
        if !stopped.get() {
            let _ = hand(order.finish())?;
        }
        Ok(())
    }

    fn mp4(
        &self,
        movie: &Movie,
        shift: i64,
        from_ns: Option<i64>,
        limits: &Limits,
        each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let id = u32::try_from(self.stream.id).unwrap_or(u32::MAX);
        let track = movie.tracks.iter().find(|t| t.id == id);
        let timescale = u64::from(track.map_or(1, |t| t.timescale).max(1));
        let ns = |pt: i64| scaled_ns(pt.saturating_add(shift), (1, timescale));
        let from = match (from_ns, track) {
            (Some(target), Some(t)) => pieria_mp4::keyframes(&t.sample_tables, limits)?
                .iter()
                .filter(|k| ns(k.presentation_time) <= target)
                .map(|k| k.offset)
                .max(),
            _ => None,
        };
        pieria_mp4::each_sample(&self.file, movie, &[id], from, limits, |s| {
            each(Coded {
                pts_ns: Some(ns(s.sample.presentation_time)),
                keyframe: s.sample.sync,
                data: s.data,
            })
        })
    }

    fn ts(
        &self,
        ts: &TransportStream,
        pid: u16,
        first: u64,
        limits: &Limits,
        each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let codec = self.codec;
        pieria_ts::each_payload(&self.file, ts, pid, limits, |p| {
            let keyframe = match codec {
                Codec::H264 => pieria_headers::h264::starts_keyframe(&p.data),
                Codec::H265 => pieria_headers::hevc::starts_keyframe(&p.data),
                Codec::Mpeg2 => pieria_headers::mpeg2::starts_keyframe(&p.data),
                Codec::Av1 | Codec::Vp8 | Codec::Vp9 | Codec::Mpeg4 => false,
            };
            each(Coded {
                pts_ns: p.pts.map(|pts| ticks_ns(first) + clock_ns(first, pts)),
                keyframe,
                data: p.data.clone(),
            })
        })
    }

    fn ps(
        &self,
        ps: &ProgramStream,
        id: u16,
        from_ns: Option<i64>,
        limits: &Limits,
        each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let each = |p: Picture| {
            each(Coded {
                pts_ns: p.pts.map(|pts| scaled_ns(pts, (1, 90_000))),
                keyframe: p.keyframe,
                data: p.data,
            })
        };
        match from_ns {
            Some(ns) => {
                let from = (i128::from(ns) * 90_000).div_euclid(1_000_000_000);
                let from = i64::try_from(from).unwrap_or(i64::MAX);
                each_picture_from(&self.file, ps, id, from, limits, each)
            }
            None => each_picture(&self.file, ps, id, limits, each),
        }
    }
}

/// Nanoseconds from `first` to `ticks` on the 33-bit clock, across its wrap: within half its
/// range before `first` counts as before.
fn clock_ns(first: u64, ticks: u64) -> i64 {
    const MASK: u64 = (1 << 33) - 1;
    let ahead = ticks.wrapping_sub(first) & MASK;
    let signed = i64::try_from(ahead).unwrap_or(0) - if ahead > MASK / 2 { 1 << 33 } else { 0 };
    scaled_ns(signed, (1, 90_000))
}

#[cfg(test)]
pub(crate) mod tests;
