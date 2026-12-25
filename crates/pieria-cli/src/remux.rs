//! `pieria remux`: copies a file's video and one audio stream into HLS segments in a folder, as
//! Melete's copy job has ffmpeg do.
//!
//! ```text
//! pieria remux FILE DIR --video N [--audio N] --starts NS,NS,... [--from SEGMENT]
//!              [--format fmp4|ts] [--offset-ms MS] [--dolby-vision] [--dolby-vision-81]
//!              [--audio-codec copy|aac|flac|alac] [--channels 1|2|6]
//!              [--audio-bitrate KBPS]
//!              [--levels CENTRE,SURROUND,LFE] [--compress OPTIONS]
//!              [--threads N]
//! pieria remux FILE DIR --audio N --starts NS,NS,... [--from SEGMENT] [--format ts]
//!              [--offset-ms MS]
//! pieria remux FILE OUT --format mkv [--streams N,N,...]
//! ```
//!
//! With `--format mkv`, streams are copied into one Matroska file instead (`remux/matroska.rs`).
//!
//! Without `--video`, the audio stream is copied alone into MPEG-TS segments, on one thread
//! (`remux/audio.rs`): segment n starts at the first audio frame shown at or after the n-th of
//! `--starts`.
//!
//! Segment n starts at the video keyframe shown at the n-th of `--starts` (nanoseconds on the
//! file's timeline, as `pieria keyframes` gives them); the copy starts with segment `--from`.
//! Segments are fMP4 (`init.mp4`, then `seg{n}.m4s`) or MPEG-TS (`seg{n}.ts`), by `--format`;
//! without it, as Melete chooses, MPEG-TS for H.264 and fMP4 for HEVC. Each is written under a
//! temporary name and renamed once complete. `segments.m3u8` lists the finished segments in HLS's form, rewritten
//! after each, and ends with `#EXT-X-ENDLIST` when the copy is done. Every time moves on by
//! `--offset-ms`. `--dolby-vision` keeps the video's Dolby Vision record; `--dolby-vision-81`
//! copies Dolby Vision profile 7 as profile 8.1 (the base layer, its RPUs rewritten, the
//! enhancement layer left out) and keeps any other profile as `--dolby-vision` does. With
//! `--threads` above 1, the default where the processor has more than one
//! core, packets are read on a thread of their own while the segments are written; `--threads 1`
//! does both on one thread, with the same output.
//!
//! Beside video, `--audio-codec aac` encodes the audio anew at `--audio-bitrate` (192 by default,
//! 384 above two channels), and in fMP4 `flac` or `alac` does so without loss
//! (`remux/converted.rs`). It's folded down to `--channels` at most (2 by default) as `--levels` says
//! and compressed as `--compress` says, as `pieria transcode` does, on its threads whatever
//! `--threads` says.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::{Error, Limits, Threads, pipeline};
use pieria_probe::{Details, Report};
use pieria_remux::{
    Chunk, Chunker, Clock, File, Fmp4, Packet, Segmenter, Streams, To81, Tracks, Ts, audio_samples,
    clocks, each_packet, start_at,
};

use crate::transcode::audio::Wanted;
use crate::{Failure, failure, open};

mod audio;
mod converted;
pub(crate) mod matroska;
pub(crate) mod output;
pub(crate) mod segment;

use converted::{Converted, Given, decoded_at};
use output::{Output, write_atomically, write_failure};

/// How many packets, and how many of their bytes, the reading thread hands over at a time: up to
/// a few seconds of a film's frames. Handing them over one at a time wakes a thread per packet,
/// which cost more than reading apart saved; `docs/benchmarks/2026-12-05-remux.md` has the
/// timings.
const BATCH_PACKETS: usize = 256;
const BATCH_BYTES: usize = 1 << 20;

/// [`Options::video`] when no `--video` is given.
pub(crate) const NO_VIDEO: usize = usize::MAX;

/// What `pieria remux` was asked to do.
#[derive(Debug, PartialEq)]
pub(crate) struct Options {
    pub(crate) file: OsString,
    pub(crate) dir: PathBuf,
    /// The video stream, or [`NO_VIDEO`] for an audio-only copy.
    pub(crate) video: usize,
    pub(crate) audio: Option<usize>,
    /// What the audio becomes, where it isn't copied.
    pub(crate) convert: Option<Wanted>,
    pub(crate) starts: Vec<i64>,
    pub(crate) from: usize,
    pub(crate) offset_ms: i64,
    pub(crate) dolby_vision: bool,
    /// Copies Dolby Vision profile 7 as profile 8.1.
    pub(crate) dolby_vision_81: bool,
    /// fMP4 when true, MPEG-TS when false, by the video's codec when not given.
    pub(crate) fmp4: Option<bool>,
    /// With more than one, packets are read on a thread of their own.
    pub(crate) threads: Threads,
}

/// Reads `pieria remux`'s arguments, after the command's name.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let (file, rest) = args.split_first()?;
    let (dir, mut rest) = rest.split_first()?;
    let mut o = Options {
        file: file.clone(),
        dir: PathBuf::from(dir),
        video: NO_VIDEO,
        audio: None,
        convert: None,
        starts: Vec::new(),
        from: 0,
        offset_ms: 0,
        dolby_vision: false,
        dolby_vision_81: false,
        fmp4: None,
        threads: Threads::default(),
    };
    let mut given = Given::default();
    while let Some((flag, after)) = rest.split_first() {
        if flag == "--dolby-vision" || flag == "--dolby-vision-81" {
            o.dolby_vision = true;
            o.dolby_vision_81 |= flag == "--dolby-vision-81";
            rest = after;
            continue;
        }
        let (value, after) = after.split_first()?;
        let value = value.to_str()?;
        match flag.to_str()? {
            "--video" => o.video = value.parse().ok()?,
            "--audio" => o.audio = Some(value.parse().ok()?),
            "--from" => o.from = value.parse().ok()?,
            "--offset-ms" => o.offset_ms = value.parse().ok()?,
            "--threads" => o.threads = Threads::new(value.parse().ok().filter(|&n| n > 0)?),
            "--format" => {
                o.fmp4 = Some(match value {
                    "fmp4" => true,
                    "ts" => false,
                    _ => return None,
                });
            }
            "--starts" => {
                o.starts = value
                    .split(',')
                    .map(|s| s.parse().ok())
                    .collect::<Option<_>>()?;
            }
            other => given.take(other, value)?,
        }
        rest = after;
    }
    o.convert = given.wanted(o.audio, o.video != NO_VIDEO)?;
    let rising = o.starts.windows(2).all(|w| matches!(w, [a, b] if a < b));
    let streams = o.video != NO_VIDEO || o.audio.is_some();
    (streams && rising && o.from < o.starts.len()).then_some(o)
}

/// Runs the copy.
pub(crate) fn remux(o: &Options) -> Result<(), Failure> {
    let source = open(&o.file)?;
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).map_err(failure)?;
    let (mkv, movie, avi, index);
    let file = match report.container {
        pieria_probe::Container::Matroska | pieria_probe::Container::WebM => {
            mkv = pieria_mkv::read(&source, &limits).map_err(failure)?;
            File::Matroska(&mkv)
        }
        pieria_probe::Container::Mp4 | pieria_probe::Container::QuickTime => {
            movie = pieria_mp4::read(&source, &limits).map_err(failure)?;
            File::Mp4(&movie)
        }
        pieria_probe::Container::MpegTs => {
            return Err(unsupported(
                "copying from a transport stream, which has no index",
            ));
        }
        pieria_probe::Container::MpegPs => {
            return Err(unsupported(
                "copying from a program stream, which has no index",
            ));
        }
        pieria_probe::Container::Ogg => return Err(unsupported("copying from an Ogg file")),
        pieria_probe::Container::Avi => {
            avi = pieria_avi::read(&source, &limits).map_err(failure)?;
            index = pieria_avi::read_index(&source, &avi, &limits).map_err(failure)?;
            File::Avi(&avi, &index)
        }
        pieria_probe::Container::Flac
        | pieria_probe::Container::Wave
        | pieria_probe::Container::Aiff
        | pieria_probe::Container::WavPack
        | pieria_probe::Container::Mp3
        | pieria_probe::Container::Adts
        | pieria_probe::Container::Ac3
        | pieria_probe::Container::Eac3
        | pieria_probe::Container::Dts
        | pieria_probe::Container::TrueHd => {
            return Err(unsupported("copying from a file of one audio stream"));
        }
    };
    if o.video == NO_VIDEO {
        return audio::copy(o, &source, &file, &report, &limits);
    }
    beside_video(o, (&source, &file), &report, &limits)
}

/// Copies the video, with the audio beside it copied or converted.
fn beside_video(
    o: &Options,
    (source, file): (&std::fs::File, &File<'_>),
    report: &Report,
    limits: &Limits,
) -> Result<(), Failure> {
    let matroska = matches!(file, File::Matroska(_));
    let (mut tracks, mut streams) = choose(report, o, matroska)?;
    let fmp4 = fmp4(o.fmp4, streams.video);
    let convert = converted::wanted(o, fmp4)?;
    let heard = streams.audio;
    if convert.is_some() {
        // Only the video is copied.
        (tracks.audio, tracks.audio_samples, streams.audio) = (None, None, None);
    }
    let mut clocks = clocks(file, &tracks).map_err(failure)?;
    let scale = clocks.0.timescale;
    let starts: Vec<i64> = o.starts.iter().map(|&ns| rescale_ns(ns, scale)).collect();
    let start = match starts.get(o.from) {
        Some(&pts) if o.from > 0 => {
            Some(start_at(source, file, tracks.video, pts, limits).map_err(failure)?)
        }
        _ => None,
    };
    let offset_ns = o.offset_ms.saturating_mul(1_000_000);
    let mut muxer = if fmp4 {
        Muxer::Fmp4(Fmp4::new(source, file, &tracks, &streams, offset_ns, limits).map_err(failure)?)
    } else {
        Muxer::Ts(Ts::new(source, file, &tracks, &streams, offset_ns, limits).map_err(failure)?)
    };
    // Refused before anything is written, so no init.mp4 claims a profile the frames don't have.
    let to_81 = To81::new(file, &tracks, &streams).map_err(failure)?;
    std::thread::scope(|scope| {
        let converted = match convert {
            Some(w) => {
                let from = match start {
                    Some(s) => decoded_at((source, file), &tracks, s, clocks.0)?,
                    None => None,
                };
                let input = (source, file);
                let (c, setup) = Converted::start(scope, (&o.file, w), input, report, from)?;
                clocks.1 = Some(c.join(&mut muxer, (file, heard), &setup)?);
                Some(c)
            }
            None => None,
        };
        std::fs::create_dir_all(&o.dir).map_err(|e| write_failure(&e))?;
        if let Muxer::Fmp4(f) = &muxer {
            write_atomically(&o.dir.join("init.mp4"), &f.init().map_err(failure)?)?;
        }
        let copy = Copy {
            to_81,
            out: Output::new(&o.dir, o.from, &o.starts, scale, fmp4),
            segmenter: Segmenter::new(starts, o.from, clocks),
            chunker: Chunker::new(),
            muxer,
            converted,
            video_clock: clocks.0,
        };
        let read = |each: &mut dyn FnMut(Packet) -> bool| {
            each_packet(source, file, &tracks, start, limits, |packet| {
                Ok(if each(packet) {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                })
            })
        };
        if o.threads.get() > 1 {
            read_ahead(copy, read)
        } else {
            on_one_thread(copy, read)
        }
    })
}

/// Reads the packets and copies them on the calling thread.
fn on_one_thread(
    mut copy: Copy<'_>,
    read: impl FnOnce(&mut dyn FnMut(Packet) -> bool) -> Result<(), Error>,
) -> Result<(), Failure> {
    let mut failed: Option<Failure> = None;
    read(
        &mut |packet| match copy.packet(packet, &mut pieria_core::buffers::give) {
            Ok(()) => true,
            Err(f) => {
                failed = Some(f);
                false
            }
        },
    )
    .map_err(failure)?;
    if let Some(f) = failed {
        return Err(f);
    }
    copy.finish(&mut pieria_core::buffers::give)
}

/// Reads the packets on a thread of its own while the calling thread copies them, so reading
/// and writing overlap; the frames' buffers go back to the reading thread for reuse.
fn read_ahead(
    mut copy: Copy<'_>,
    read: impl FnOnce(&mut dyn FnMut(Packet) -> bool) -> Result<(), Error> + Send,
) -> Result<(), Failure> {
    let batch = pipeline::Batch {
        items: BATCH_PACKETS,
        bytes: BATCH_BYTES,
        weigh: |p: &Packet| p.data.len(),
    };
    pipeline::read_ahead(
        batch,
        |feed| read(&mut |packet| feed.send(packet)),
        |packets| {
            while let Some(packet) = packets.next() {
                copy.packet(packet.map_err(failure)?, &mut |b| packets.give(b))?;
            }
            copy.finish(&mut |b| packets.give(b))
        },
    )
    .map_err(failure)?
}

/// A copy under way: where each packet goes, and what writes it there.
struct Copy<'a> {
    /// Rewrites Dolby Vision profile 7 frames as 8.1, where asked.
    to_81: Option<To81>,
    out: Output<'a>,
    segmenter: Segmenter,
    chunker: Chunker,
    muxer: Muxer,
    /// The audio, where it's converted: the packets read are then the video's only.
    converted: Option<Converted>,
    video_clock: Clock,
}

impl Copy<'_> {
    /// Places `packet`, writing the chunks it completes; `give` takes their frames' buffers.
    fn packet(
        &mut self,
        mut packet: Packet,
        give: &mut impl FnMut(Vec<u8>),
    ) -> Result<(), Failure> {
        if let Some(t) = &mut self.to_81 {
            t.packet(&mut packet).map_err(failure)?;
        }
        let dts = packet.dts;
        let placed = self.segmenter.push(packet);
        self.placed(placed, give)?;
        self.convert(Some((dts, self.video_clock)), give)
    }

    /// Places the converted audio, if any, up to the video frame decoded at `until`, or all of it.
    fn convert(
        &mut self,
        until: Option<(i64, Clock)>,
        give: &mut impl FnMut(Vec<u8>),
    ) -> Result<(), Failure> {
        let Some(c) = &mut self.converted else {
            return Ok(());
        };
        let placed = c.feed(&mut self.segmenter, until)?;
        self.placed(placed, give)
    }

    /// Writes the chunks that frames now `placed` complete.
    fn placed(
        &mut self,
        placed: Vec<(usize, Packet)>,
        give: &mut impl FnMut(Vec<u8>),
    ) -> Result<(), Failure> {
        for (segment, packet) in placed {
            let chunks = self.chunker.push(segment, packet);
            self.write(chunks, give)?;
        }
        Ok(())
    }

    /// Writes the chunks still held, then the finished list.
    fn finish(mut self, give: &mut impl FnMut(Vec<u8>)) -> Result<(), Failure> {
        self.convert(None, give)?;
        let placed = self.segmenter.finish();
        self.placed(placed, give)?;
        let chunks = self.chunker.finish();
        self.write(chunks, give)?;
        // Hosts list every segment from the starts and wait for each file: one that would be
        // missing fails the copy rather than leaving them waiting.
        if !self.segmenter.reached_last() {
            return Err(failure(Error::Invalid {
                at: 0,
                what: "a start time that isn't a keyframe the copy met",
            }));
        }
        self.out.finish()
    }

    fn write(&mut self, chunks: Vec<Chunk>, give: &mut impl FnMut(Vec<u8>)) -> Result<(), Failure> {
        for chunk in chunks {
            match &mut self.muxer {
                Muxer::Fmp4(f) => self.out.add(&chunk, f.fragment(&chunk).map_err(failure)?)?,
                Muxer::Ts(t) => self.out.add(&chunk, t.chunk(&chunk).map_err(failure)?)?,
            }
            for frame in chunk.video.into_iter().chain(chunk.audio) {
                give(frame.data);
            }
        }
        Ok(())
    }
}

/// What writes the segments.
enum Muxer {
    Fmp4(Fmp4),
    Ts(Ts),
}

/// The tracks to copy and their reports, as the options name them by place in the report.
/// Matroska stores no decode times, so its video's frame rate and frames held back must be known
/// to work them out; MP4 stores them, and needs neither.
pub(crate) fn choose<'r>(
    report: &'r Report,
    o: &Options,
    matroska: bool,
) -> Result<(Tracks, Streams<'r>), Failure> {
    let (tracks, mut streams) = select(report, o.video, o.audio, matroska, o.fmp4)?;
    streams.dolby_vision = o.dolby_vision;
    streams.dolby_vision_to_81 = o.dolby_vision_81;
    Ok((tracks, streams))
}

fn select(
    report: &Report,
    video_index: usize,
    audio_index: Option<usize>,
    matroska: bool,
    use_fmp4: Option<bool>,
) -> Result<(Tracks, Streams<'_>), Failure> {
    let usage = || Failure::new(2, "--video or --audio names a stream the file doesn't have");
    let video = report.streams.get(video_index).ok_or_else(usage)?;
    let Details::Video(v) = &video.details else {
        return Err(Failure::new(2, "--video names a stream that isn't video"));
    };
    let audio = audio_index
        .map(|i| report.streams.get(i).ok_or_else(usage))
        .transpose()?;
    if audio.is_some_and(|a| !matches!(a.details, Details::Audio(_))) {
        return Err(Failure::new(2, "--audio names a stream that isn't audio"));
    }
    let (frame_rate, reorder_frames) = match (v.frame_rate, v.reorder_frames) {
        (Some(rate), Some(reorder)) => (rate, reorder),
        _ if matroska => {
            return Err(unsupported(
                "Matroska video whose frame rate or frames held back aren't known",
            ));
        }
        (rate, _) => (rate.unwrap_or((1, 1)), 0),
    };
    let tracks = Tracks {
        video: video.id,
        audio: audio.map(|a| a.id),
        reorder_frames,
        frame_rate,
        // Counted in samples, as ffmpeg's copies time them, but for MP4 into fMP4, where its
        // copies keep the stored times.
        audio_samples: audio
            .filter(|_| matroska || !fmp4(use_fmp4, video))
            .and_then(audio_samples),
    };
    let streams = Streams {
        video,
        audio,
        dolby_vision: false,
        dolby_vision_to_81: false,
    };
    Ok((tracks, streams))
}

/// Whether the copy writes fMP4: as `--format` says, or for HEVC, as Melete chooses.
fn fmp4(format: Option<bool>, video: &pieria_probe::Stream) -> bool {
    format.unwrap_or(video.codec == pieria_probe::Codec::Hevc)
}

fn unsupported(what: &'static str) -> Failure {
    failure(Error::Unsupported { at: 0, what })
}

/// Nanoseconds in a clock's ticks, rounded to the nearest.
fn rescale_ns(ns: i64, timescale: u32) -> i64 {
    checked_ticks(ns, timescale).unwrap_or(0)
}

fn checked_ticks(ns: i64, timescale: u32) -> Option<i64> {
    let scaled = i128::from(ns) * i128::from(timescale);
    let rounded = (scaled + scaled.signum() * 500_000_000) / 1_000_000_000;
    i64::try_from(rounded).ok()
}
