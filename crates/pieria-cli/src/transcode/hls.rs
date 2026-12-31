//! `pieria transcode`'s HLS segments: each segment's pictures and audio frames as an MPEG-TS
//! file (`seg{n}.ts`) or an fMP4 fragment (`seg{n}.m4s`, after `init.mp4`), written as
//! `pieria remux` writes its segments, under a temporary name renamed once complete, with
//! `segments.m3u8` listing those finished.
//!
//! Every time is on the file's timeline, moved on by `--offset-ms`. MPEG-TS adds 1.4 s more,
//! as ffmpeg's muxer does; its frames go in decode order across the two streams, video first
//! where they tie. An fMP4 segment is one fragment holding the video's samples, then the
//! audio's; the video counts 90 kHz ticks, the audio its samples. Each picture lasts until the
//! next, the last of a segment until the next segment's first; each audio frame its samples, or
//! where it's copied until the next. Pictures coded in another order than they're shown in are
//! decoded at the segment's times in order, less a delay that is the same for the whole run, so
//! that none is shown before it's decoded ([`order`]).

use std::path::Path;

use pieria_core::Error;
use pieria_fmp4::{
    AudioCodec, ExtraBox, SampleEntry, TrackRun, TrackSetup, VideoCodec as Mp4Video, setup,
};
use pieria_remux::Carried;
use pieria_ts::{Codec as TsCodec, StreamSetup, Writer};

use super::audio::{AudioFrame, AudioSetup};
use super::encoders::VideoCodec;
use super::light;
use super::order;
use super::output::{Leftovers, Output};
use super::setup::Described;
use super::units::{ParameterSets, Sample};
use crate::remux::output::{Output as Segments, write_atomically, write_failure};
use crate::{Failure, failure};

/// MPEG-TS's clock, and the clock fMP4's video counts in.
const CLOCK: u32 = 90_000;
const VIDEO_ID: u32 = 1;
pub(crate) const AUDIO_ID: u32 = 2;
/// The packet IDs ffmpeg gives a program's video and audio.
const VIDEO_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;

/// The longest decoding is put before showing in MPEG-TS: its times start 1.4 s after zero, and its
/// clock runs 0.7 s ahead of decoding.
const TS_ROOM_NS: i64 = 500_000_000;

/// The most MPEG-TS bytes gathered before they're written, but for the last frame's.
const PIECE: usize = 1 << 20;

/// One picture to write: its time in nanoseconds on the file's timeline, and its sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) ns: i64,
    pub(crate) sample: Sample,
}

/// One segment's content.
pub(crate) struct Segment<'a> {
    pub(crate) number: usize,
    pub(crate) pictures: &'a [Picture],
    /// When its last picture ends: the next segment's first picture's time, or the last's plus
    /// a frame's duration at the end of the stream.
    pub(crate) end_ns: i64,
    pub(crate) audio: &'a [AudioFrame],
    /// Whether the segment ends with these pictures: a segment longer than one encoder call
    /// takes comes in parts.
    pub(crate) ends: bool,
}

/// The video's codec, picture size and colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VideoSetup {
    pub(crate) codec: VideoCodec,
    pub(crate) size: [u32; 2],
    /// H.273's primaries, transfer and matrix, and whether the range is full, where known.
    pub(crate) colour: Option<([u8; 3], bool)>,
    /// The pixels' shape, width to height, unless square or unsaid.
    pub(crate) aspect: Option<[u16; 2]>,
}

/// Writes the segments.
pub(crate) struct Hls<'a> {
    dir: &'a Path,
    out: Segments<'a>,
    offset_ns: i64,
    /// The streams, once the first picture and the audio's first block are in.
    video: Option<VideoSetup>,
    audio: Option<AudioSetup>,
    /// What the pictures' samples stand for.
    described: Described,
    /// Made from the first segment's parameter sets.
    muxer: Option<Muxer>,
    fmp4: bool,
    /// How much sooner than they're shown in turn pictures are decoded, and the most there's room
    /// for.
    delay_ns: i64,
    room_ns: i64,
    /// The segment written in parts so far, if one is under way, and its first picture's time.
    open: Option<(usize, i64)>,
    /// Its temporary file, removed if the run stops before the segment is whole.
    leftovers: Leftovers,
    /// The number of the last segment asked for.
    last: usize,
}

enum Muxer {
    Ts(Writer),
    Fmp4 { sequence: u32 },
}

impl<'a> Hls<'a> {
    /// Segments in `dir`, the first numbered `first`, each starting at its time in `starts_ns`.
    pub(crate) fn new(
        dir: &'a Path,
        (first, starts_ns): (usize, &[i64]),
        fmp4: bool,
        offset_ns: i64,
    ) -> Result<Self, Failure> {
        crate::locked::create_dir_all(dir).map_err(|e| write_failure(&e))?;
        Ok(Self {
            dir,
            out: Segments::new(dir, first, starts_ns, CLOCK, fmp4),
            last: (first + starts_ns.len()).saturating_sub(1),
            offset_ns,
            video: None,
            audio: None,
            described: Described::default(),
            muxer: None,
            fmp4,
            delay_ns: 0,
            room_ns: match fmp4 {
                // No time before zero can be written.
                true => offset_ns.saturating_add(starts_ns.first().map_or(0, |&s| s.min(0))),
                false => TS_ROOM_NS,
            },
            open: None,
            leftovers: Leftovers::default(),
        })
    }

    /// The muxer for a stream coded with `sets`, and for fMP4 the init segment written.
    fn start(&self, sets: &ParameterSets) -> Result<Muxer, Failure> {
        let video = self
            .video
            .ok_or_else(|| Failure::new(5, "segments written before the streams were set"))?;
        let record = sets.record(video.codec).map_err(failure)?;
        if !self.fmp4 {
            let codec = match video.codec {
                VideoCodec::H264 => TsCodec::H264 { record },
                VideoCodec::H265 => TsCodec::Hevc { record },
                // Refused with the options, before anything is opened.
                VideoCodec::Av1 => {
                    return Err(Failure::new(4, "MPEG-TS segments don't carry AV1"));
                }
            };
            let mut setups = vec![StreamSetup {
                pid: VIDEO_PID,
                codec,
                language: None,
            }];
            if let Some(a) = &self.audio {
                setups.push(audio_stream(a)?);
            }
            return Ok(Muxer::Ts(Writer::new(&setups).map_err(failure)?));
        }
        let mut track = video_track(video, record).map_err(failure)?;
        track.extra.extend(light::boxes(&self.described));
        let mut tracks = vec![track];
        if let Some(a) = &self.audio {
            tracks.push(audio_track(a).map_err(failure)?);
        }
        let init = pieria_fmp4::init_segment(&tracks).map_err(failure)?;
        write_atomically(&self.dir.join("init.mp4"), &init)?;
        Ok(Muxer::Fmp4 { sequence: 1 })
    }
}

impl Output for Hls<'_> {
    fn set_streams(&mut self, video: VideoSetup, audio: Option<AudioSetup>) {
        self.video = Some(video);
        self.audio = audio;
    }

    fn set_delay(&mut self, ns: i64) {
        self.delay_ns = ns.min(self.room_ns).max(0);
    }

    fn set_described(&mut self, described: Described) {
        self.described = described;
    }

    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure> {
        if self.muxer.is_none() {
            self.muxer = Some(self.start(sets)?);
        }
        let part = self.dir.join(format!(
            "seg{}.{}.part",
            segment.number,
            if self.fmp4 { "m4s" } else { "ts" }
        ));
        // Written on to the segment's temporary file; it's put in place once whole.
        self.leftovers.add(part.clone());
        let decoded = order::decoded(segment.pictures, self.delay_ns);
        let bytes = match &mut self.muxer {
            Some(Muxer::Ts(writer)) => {
                let out = &mut self.out;
                let mut piece = |bytes: &[u8]| out.append(segment.number, bytes);
                let audio = self.audio.as_ref();
                let with = (self.offset_ns, audio);
                Ok(ts(writer, (segment, &decoded), with, &mut piece)?)
            }
            Some(Muxer::Fmp4 { sequence }) => {
                let end = segment.end_ns.saturating_sub(self.delay_ns);
                let with = (self.offset_ns, self.audio.as_ref());
                let fragment = fragment(*sequence, segment, (&decoded, end), with);
                *sequence = sequence.saturating_add(1);
                fragment
            }
            None => Ok(Vec::new()),
        }
        .map_err(failure)?;
        let first = segment.pictures.first().map_or(segment.end_ns, |p| p.ns);
        let (_, start) = *self.open.get_or_insert((segment.number, first));
        if !segment.ends {
            return self.out.append(segment.number, &bytes);
        }
        self.open = None;
        let length = seconds(segment.end_ns.saturating_sub(start));
        match segment.number == self.last {
            true => self.out.end_last(segment.number, &bytes, length)?,
            false => self.out.end(segment.number, &bytes, length)?,
        }
        self.leftovers.forget(&part);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(), Failure> {
        self.out.finish()
    }
}

/// The video track's setup: `avc1`, `hvc1` or `av01` with its record, counting 90 kHz ticks.
pub(crate) fn video_track(video: VideoSetup, record: Vec<u8>) -> Result<TrackSetup, Error> {
    let codec = match video.codec {
        VideoCodec::H264 => Mp4Video::Avc { config: record },
        VideoCodec::H265 => Mp4Video::Hevc {
            config: record,
            dolby_vision: None,
        },
        VideoCodec::Av1 => Mp4Video::Av1 { config: record },
    };
    let side = |n: u32| {
        u16::try_from(n).map_err(|_| Error::Unsupported {
            at: 0,
            what: "a picture too large for MP4",
        })
    };
    Ok(TrackSetup {
        id: VIDEO_ID,
        timescale: CLOCK,
        language: None,
        entry: SampleEntry::Video {
            width: side(video.size[0])?,
            height: side(video.size[1])?,
            codec,
        },
        extra: (video.colour.map(colr).into_iter())
            .chain(video.aspect.map(pasp))
            .collect(),
    })
}

/// A `colr` box of type `nclx`: the three code points as 16 bits each, then a byte whose top
/// bit says the range is full, as ffmpeg writes it (`docs/observations/mp4-to-matroska.md`).
fn colr(([primaries, transfer, matrix], full): ([u8; 3], bool)) -> ExtraBox {
    let mut body = b"nclx".to_vec();
    for code in [primaries, transfer, matrix] {
        body.extend_from_slice(&u16::from(code).to_be_bytes());
    }
    body.push(if full { 0x80 } else { 0 });
    ExtraBox {
        kind: *b"colr",
        body,
    }
}

/// A `pasp` box: the pixels' width to height, as 32 bits each.
fn pasp(aspect: [u16; 2]) -> ExtraBox {
    let body = aspect.map(|n| u32::from(n).to_be_bytes()).concat();
    ExtraBox {
        kind: *b"pasp",
        body,
    }
}

/// The audio stream's setup in MPEG-TS: AAC's, or the stream's own.
fn audio_stream(audio: &AudioSetup) -> Result<StreamSetup, Failure> {
    match audio.described.as_deref().map(|d| &d.carried) {
        None => Ok(StreamSetup {
            pid: AUDIO_PID,
            codec: TsCodec::Aac {
                config: audio.config.to_vec(),
            },
            language: None,
        }),
        Some(Carried::Ts(stream)) => Ok(stream.clone()),
        // Refused with the options, before anything is opened.
        Some(Carried::Mp4(_)) => Err(Failure::new(4, "MPEG-TS segments don't carry this audio")),
    }
}

/// The audio track's setup: the stream's own, or `mp4a` with AAC's configuration, counting
/// samples.
pub(crate) fn audio_track(audio: &AudioSetup) -> Result<TrackSetup, Error> {
    if let Some(track) = audio.mp4() {
        return Ok(track.clone());
    }
    let esds = setup::esds(
        // ffmpeg gives the track's ID.
        AUDIO_ID as u16,
        setup::object_type::AAC,
        audio.bit_rate,
        audio.bit_rate,
        Some(&audio.config),
    )?;
    Ok(TrackSetup {
        id: AUDIO_ID,
        timescale: audio.sample_rate,
        language: None,
        entry: SampleEntry::Audio {
            sample_rate: audio.sample_rate,
            channels: u16::from(audio.channels),
            sample_size: 16,
            codec: AudioCodec::Mp4a { esds },
        },
        extra: Vec::new(),
    })
}

/// A segment as MPEG-TS, its pictures decoded at the times beside it, handed to `piece` a megabyte or so at a time, so that it isn't held in
/// memory beside its samples; gives what's left at the end.
fn ts(
    writer: &mut Writer,
    (segment, decoded): (&Segment<'_>, &[i64]),
    (offset_ns, audio): (i64, Option<&AudioSetup>),
    piece: &mut dyn FnMut(&[u8]) -> Result<(), Failure>,
) -> Result<Vec<u8>, Failure> {
    let at = |ns: i64| ticks(ns.saturating_add(offset_ns), CLOCK);
    let mut frames: Vec<pieria_ts::Frame<'_>> = segment
        .pictures
        .iter()
        .zip(decoded)
        .map(|(p, &decoded)| pieria_ts::Frame {
            stream: 0,
            pts: at(p.ns),
            dts: at(decoded),
            keyframe: p.sample.keyframe,
            data: &p.sample.data,
        })
        .collect();
    if let Some(a) = audio {
        frames.extend(segment.audio.iter().map(|f| {
            let t = a.in_ts(f, offset_ns, CLOCK);
            pieria_ts::Frame {
                stream: 1,
                pts: t,
                dts: t,
                keyframe: true,
                data: &f.data,
            }
        }));
    }
    // A stable sort keeps each stream's order; a tie puts the video first.
    frames.sort_by_key(|f| (f.dts, f.stream));
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    for frame in &frames {
        writer.write_frame(frame, &mut out).map_err(failure)?;
        if out.len() >= PIECE {
            piece(&out)?;
            out.clear();
        }
    }
    writer.end_chunk(&mut out);
    Ok(out)
}

/// A segment as one fMP4 fragment, its pictures decoded at the times beside it, and the first after
/// them at `end`.
fn fragment(
    sequence: u32,
    segment: &Segment<'_>,
    (decoded, end): (&[i64], i64),
    (offset_ns, audio): (i64, Option<&AudioSetup>),
) -> Result<Vec<u8>, Error> {
    let at = |ns: i64| ticks(ns.saturating_add(offset_ns), CLOCK);
    let mut video = Vec::with_capacity(segment.pictures.len());
    let next = decoded.iter().skip(1).chain([&end]);
    for (i, ((p, &now), &next)) in segment.pictures.iter().zip(decoded).zip(next).enumerate() {
        let offset = at(p.ns).saturating_sub(at(now));
        video.push(pieria_fmp4::Sample {
            data: &p.sample.data,
            duration: duration(at(next).saturating_sub(at(now)))?,
            composition_offset: i32::try_from(offset).map_err(|_| out_of_range())?,
            // A fragment names no key picture after its first, as the processor's encoder codes
            // where a scene starts: a player starts at a segment.
            sync: p.sample.keyframe && i == 0,
        });
    }
    let mut runs = Vec::with_capacity(2);
    if let Some(&first) = decoded.first() {
        runs.push(TrackRun {
            track_id: VIDEO_ID,
            base_decode_time: base(at(first))?,
            samples: &video,
        });
    }
    let laid = audio.and_then(|a| Some((a, a.laid(segment.audio)?)));
    let (first, durations) = laid.map_or((None, Vec::new()), |(a, (first, durations))| {
        (Some((a, first)), durations)
    });
    let sound: Vec<pieria_fmp4::Sample<'_>> = segment
        .audio
        .iter()
        .zip(durations)
        .map(|(f, duration)| pieria_fmp4::Sample {
            data: &f.data,
            duration,
            composition_offset: 0,
            sync: true,
        })
        .collect();
    if let Some((a, first)) = first {
        let offset = ticks(offset_ns, a.timescale());
        runs.push(TrackRun {
            track_id: AUDIO_ID,
            base_decode_time: base(first.saturating_add(offset))?,
            samples: &sound,
        });
    }
    pieria_fmp4::fragment(sequence, &runs)
}

/// Nanoseconds in ticks of a clock with `rate` a second, rounded to the nearest.
pub(crate) fn ticks(ns: i64, rate: u32) -> i64 {
    let scaled = i128::from(ns) * i128::from(rate);
    let half = 500_000_000 * scaled.signum();
    i64::try_from((scaled + half) / 1_000_000_000).unwrap_or(0)
}

fn seconds(ns: i64) -> f64 {
    // Lossy only past 2^53 ns, about 104 days.
    #[allow(
        clippy::cast_precision_loss,
        reason = "times well within f64's exact range"
    )]
    let s = ns as f64 / 1e9;
    s
}

fn duration(ticks: i64) -> Result<u32, Error> {
    u32::try_from(ticks.max(0)).map_err(|_| out_of_range())
}

/// A fragment's first decode time, which can't be before zero: with `--offset-ms` too small for
/// the audio's priming, fMP4 can't hold the stream.
fn base(ticks: i64) -> Result<u64, Error> {
    u64::try_from(ticks).map_err(|_| out_of_range())
}

fn out_of_range() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a time before zero or a duration an fMP4 fragment can't hold (--offset-ms moves times on)",
    }
}

#[cfg(test)]
mod tests;
