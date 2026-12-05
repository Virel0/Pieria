//! `pieria remux`: copies a file's video and one audio stream into HLS segments in a folder, as
//! Melete's copy job has ffmpeg do.
//!
//! ```text
//! pieria remux FILE DIR --video N [--audio N] --starts NS,NS,... [--from SEGMENT]
//!              [--format fmp4|ts] [--offset-ms MS] [--dolby-vision]
//! ```
//!
//! Segment n starts at the video keyframe shown at the n-th of `--starts` (nanoseconds on the
//! file's timeline, as `pieria keyframes` gives them); the copy starts with segment `--from`.
//! Segments are fMP4 (`init.mp4`, then `seg{n}.m4s`) or MPEG-TS (`seg{n}.ts`), by `--format`;
//! without it, as Melete chooses, MPEG-TS for H.264 and fMP4 for HEVC. Each is written under a
//! temporary name and renamed once complete. `segments.m3u8` lists the finished segments in HLS's form, rewritten
//! after each, and ends with `#EXT-X-ENDLIST` when the copy is done. Every time moves on by
//! `--offset-ms`.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Write as _;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::{Error, Limits};
use pieria_probe::{Details, Report};
use pieria_remux::{
    Chunk, Chunker, File, Fmp4, Segmenter, Streams, Tracks, Ts, clocks, each_packet, start_at,
};

use crate::{Failure, failure, open};

/// What `pieria remux` was asked to do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) file: OsString,
    pub(crate) dir: PathBuf,
    pub(crate) video: usize,
    pub(crate) audio: Option<usize>,
    pub(crate) starts: Vec<i64>,
    pub(crate) from: usize,
    pub(crate) offset_ms: i64,
    pub(crate) dolby_vision: bool,
    /// fMP4 when true, MPEG-TS when false, by the video's codec when not given.
    pub(crate) fmp4: Option<bool>,
}

/// Reads `pieria remux`'s arguments, after the command's name.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let (file, rest) = args.split_first()?;
    let (dir, mut rest) = rest.split_first()?;
    let mut o = Options {
        file: file.clone(),
        dir: PathBuf::from(dir),
        video: usize::MAX,
        audio: None,
        starts: Vec::new(),
        from: 0,
        offset_ms: 0,
        dolby_vision: false,
        fmp4: None,
    };
    while let Some((flag, after)) = rest.split_first() {
        if flag == "--dolby-vision" {
            o.dolby_vision = true;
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
            _ => return None,
        }
        rest = after;
    }
    let rising = o.starts.windows(2).all(|w| matches!(w, [a, b] if a < b));
    (o.video != usize::MAX && rising && o.from < o.starts.len()).then_some(o)
}

/// Runs the copy.
pub(crate) fn remux(o: &Options) -> Result<(), Failure> {
    let source = open(&o.file)?;
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).map_err(failure)?;
    let (mkv, movie);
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
        pieria_probe::Container::Ogg => return Err(unsupported("copying from an Ogg file")),
    };
    let matroska = matches!(file, File::Matroska(_));
    let (tracks, streams) = choose(&report, o, matroska)?;
    let clocks = clocks(&file, &tracks).map_err(failure)?;
    let scale = clocks.0.timescale;
    let starts: Vec<i64> = o.starts.iter().map(|&ns| rescale_ns(ns, scale)).collect();
    let start = match starts.get(o.from) {
        Some(&pts) if o.from > 0 => {
            Some(start_at(&source, &file, tracks.video, pts, &limits).map_err(failure)?)
        }
        _ => None,
    };
    let offset_ns = o.offset_ms.saturating_mul(1_000_000);
    let fmp4 = o
        .fmp4
        .unwrap_or(streams.video.codec == pieria_probe::Codec::Hevc);
    let mut muxer = if fmp4 {
        Muxer::Fmp4(
            Fmp4::new(&source, &file, &tracks, &streams, offset_ns, &limits).map_err(failure)?,
        )
    } else {
        Muxer::Ts(Ts::new(&source, &file, &tracks, &streams, offset_ns, &limits).map_err(failure)?)
    };
    std::fs::create_dir_all(&o.dir).map_err(|e| write_failure(&e))?;
    if let Muxer::Fmp4(f) = &muxer {
        write_atomically(&o.dir.join("init.mp4"), &f.init().map_err(failure)?)?;
    }
    let mut out = Output::new(&o.dir, o.from, &o.starts, scale, fmp4);
    let mut segmenter = Segmenter::new(starts, o.from, clocks);
    let mut chunker = Chunker::new();
    let mut failed: Option<Failure> = None;
    let mut handle = |chunks: Vec<Chunk>, muxer: &mut Muxer| -> Result<(), Failure> {
        for chunk in chunks {
            match muxer {
                Muxer::Fmp4(f) => out.add(&chunk, f.fragment(&chunk).map_err(failure)?)?,
                Muxer::Ts(t) => out.add(&chunk, t.chunk(&chunk).map_err(failure)?)?,
            }
            // The frames' buffers go back for the reader to reuse.
            for frame in chunk.video.into_iter().chain(chunk.audio) {
                pieria_core::buffers::give(frame.data);
            }
        }
        Ok(())
    };
    each_packet(&source, &file, &tracks, start, &limits, |packet| {
        for (segment, placed) in segmenter.push(packet) {
            if let Err(f) = handle(chunker.push(segment, placed), &mut muxer) {
                failed = Some(f);
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    })
    .map_err(failure)?;
    if let Some(f) = failed {
        return Err(f);
    }
    for (segment, placed) in segmenter.finish() {
        handle(chunker.push(segment, placed), &mut muxer)?;
    }
    handle(chunker.finish(), &mut muxer)?;
    out.finish()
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
    let usage = || Failure::new(2, "--video or --audio names a stream the file doesn't have");
    let video = report.streams.get(o.video).ok_or_else(usage)?;
    let Details::Video(v) = &video.details else {
        return Err(Failure::new(2, "--video names a stream that isn't video"));
    };
    let audio = o
        .audio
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
    };
    let streams = Streams {
        video,
        audio,
        dolby_vision: o.dolby_vision,
    };
    Ok((tracks, streams))
}

fn unsupported(what: &'static str) -> Failure {
    failure(Error::Unsupported { at: 0, what })
}

/// Nanoseconds in a clock's ticks, rounded to the nearest.
fn rescale_ns(ns: i64, timescale: u32) -> i64 {
    let scaled = i128::from(ns) * i128::from(timescale);
    let rounded = (scaled + scaled.signum() * 500_000_000) / 1_000_000_000;
    i64::try_from(rounded).unwrap_or(0)
}

/// The segment files and the list of finished ones.
struct Output<'a> {
    dir: &'a Path,
    first: usize,
    /// Each segment's start, in seconds.
    starts: Vec<f64>,
    /// The segment being written, its file, and where its video ends so far, in seconds.
    current: Option<(usize, std::fs::File, f64)>,
    /// The finished segments' lengths, from `first` on.
    lengths: Vec<f64>,
    /// The video's ticks per second.
    scale: u32,
    /// Whether the segments are fMP4, rather than MPEG-TS.
    fmp4: bool,
}

impl<'a> Output<'a> {
    fn new(dir: &'a Path, first: usize, starts_ns: &[i64], scale: u32, fmp4: bool) -> Self {
        Self {
            dir,
            first,
            starts: starts_ns.iter().map(|&ns| seconds(ns)).collect(),
            current: None,
            lengths: Vec::new(),
            scale,
            fmp4,
        }
    }

    fn add(&mut self, chunk: &Chunk, bytes: &[u8]) -> Result<(), Failure> {
        if self
            .current
            .as_ref()
            .is_some_and(|(n, ..)| *n != chunk.segment)
        {
            self.close()?;
        }
        if self.current.is_none() {
            let file =
                std::fs::File::create(self.part(chunk.segment)).map_err(|e| write_failure(&e))?;
            self.current = Some((chunk.segment, file, f64::NEG_INFINITY));
        }
        if let Some((_, file, end)) = self.current.as_mut() {
            file.write_all(bytes).map_err(|e| write_failure(&e))?;
            *end = end.max(video_end(chunk, self.scale));
        }
        Ok(())
    }

    /// Finishes the segment being written: renames it into place and lists it.
    fn close(&mut self) -> Result<(), Failure> {
        let Some((n, file, end)) = self.current.take() else {
            return Ok(());
        };
        drop(file);
        std::fs::rename(self.part(n), self.dir.join(self.name(n)))
            .map_err(|e| write_failure(&e))?;
        let start = self.starts.get(n).copied().unwrap_or(0.0);
        let length = self.starts.get(n + 1).copied().unwrap_or(end) - start;
        self.lengths.push(length.max(0.0));
        self.write_list(false)
    }

    /// Segment `n`'s file name.
    fn name(&self, n: usize) -> String {
        format!("seg{n}.{}", if self.fmp4 { "m4s" } else { "ts" })
    }

    /// Where segment `n` is written before it's complete.
    fn part(&self, n: usize) -> PathBuf {
        self.dir.join(format!("{}.part", self.name(n)))
    }

    fn finish(mut self) -> Result<(), Failure> {
        self.close()?;
        self.write_list(true)
    }

    fn write_list(&self, ended: bool) -> Result<(), Failure> {
        let target = self.lengths.iter().copied().fold(0.0f64, f64::max).ceil();
        let (version, map) = if self.fmp4 {
            (7, "#EXT-X-MAP:URI=\"init.mp4\"\n")
        } else {
            (3, "")
        };
        let mut list = String::new();
        let _ = write!(
            list,
            "#EXTM3U\n#EXT-X-VERSION:{version}\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:{}\n{map}",
            self.first
        );
        for (i, length) in self.lengths.iter().enumerate() {
            let _ = write!(
                list,
                "#EXTINF:{length:.6},\n{}\n",
                self.name(self.first + i)
            );
        }
        if ended {
            list.push_str("#EXT-X-ENDLIST\n");
        }
        write_atomically(&self.dir.join("segments.m3u8"), list.as_bytes())
    }
}

/// Where a chunk's video ends, in seconds on the file's timeline: its latest frame's
/// presentation time plus its duration.
fn video_end(chunk: &Chunk, scale: u32) -> f64 {
    chunk
        .video
        .iter()
        .map(|f| {
            let end = f
                .pts
                .saturating_add(i64::try_from(f.duration).unwrap_or(i64::MAX));
            seconds(rescale_ns_back(end, scale))
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Ticks of a clock in nanoseconds.
fn rescale_ns_back(ticks: i64, timescale: u32) -> i64 {
    let ns = i128::from(ticks) * 1_000_000_000 / i128::from(timescale.max(1));
    i64::try_from(ns).unwrap_or(0)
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

/// Writes `bytes` to `path` through a temporary file renamed into place, so a reader never sees
/// it half written.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(OsStr::new(".part"));
    std::fs::write(&tmp, bytes).map_err(|e| write_failure(&e))?;
    std::fs::rename(&tmp, path).map_err(|e| write_failure(&e))
}

fn write_failure(e: &std::io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}
