//! `pieria remux`: copies a file's video and one audio stream into HLS segments in a folder, as
//! Melete's copy job has ffmpeg do.
//!
//! ```text
//! pieria remux FILE DIR --video N [--audio N] --starts NS,NS,... [--from SEGMENT]
//!              [--format fmp4|ts] [--offset-ms MS] [--dolby-vision] [--dolby-vision-81]
//!              [--threads N]
//! ```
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

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Write as _;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::{Error, Limits, Threads, pipeline};
use pieria_probe::{Details, Report};
use pieria_remux::{
    Chunk, Chunker, File, Fmp4, Packet, Segmenter, Streams, To81, Tracks, Ts, clocks, each_packet,
    start_at,
};

use crate::{Failure, failure, open};

/// How many packets, and how many of their bytes, the reading thread hands over at a time: up to
/// a few seconds of a film's frames. Handing them over one at a time wakes a thread per packet,
/// which cost more than reading apart saved; `docs/benchmarks/2026-12-05-remux.md` has the
/// timings.
const BATCH_PACKETS: usize = 256;
const BATCH_BYTES: usize = 1 << 20;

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
        video: usize::MAX,
        audio: None,
        starts: Vec::new(),
        from: 0,
        offset_ms: 0,
        dolby_vision: false,
        dolby_vision_81: false,
        fmp4: None,
        threads: Threads::default(),
    };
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
    let muxer = if fmp4 {
        Muxer::Fmp4(
            Fmp4::new(&source, &file, &tracks, &streams, offset_ns, &limits).map_err(failure)?,
        )
    } else {
        Muxer::Ts(Ts::new(&source, &file, &tracks, &streams, offset_ns, &limits).map_err(failure)?)
    };
    // Refused before anything is written, so no init.mp4 claims a profile the frames don't have.
    let to_81 = To81::new(&file, &tracks, &streams).map_err(failure)?;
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
    };
    let read = |each: &mut dyn FnMut(Packet) -> bool| {
        each_packet(&source, &file, &tracks, start, &limits, |packet| {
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
        for (segment, placed) in self.segmenter.push(packet) {
            let chunks = self.chunker.push(segment, placed);
            self.write(chunks, give)?;
        }
        Ok(())
    }

    /// Writes the chunks still held, then the finished list.
    fn finish(mut self, give: &mut impl FnMut(Vec<u8>)) -> Result<(), Failure> {
        for (segment, placed) in self.segmenter.finish() {
            let chunks = self.chunker.push(segment, placed);
            self.write(chunks, give)?;
        }
        let chunks = self.chunker.finish();
        self.write(chunks, give)?;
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
        dolby_vision_to_81: o.dolby_vision_81,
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
