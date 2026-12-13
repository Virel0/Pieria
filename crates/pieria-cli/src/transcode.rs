//! `pieria transcode`: decodes a video stream on the GPU, processes its pictures there (scaling,
//! tone mapping, burned-in subtitles), encodes them again on the GPU, converts an audio stream
//! to AAC, and writes HLS segments, as Melete's transcode job has ffmpeg do.
//!
//! ```text
//! pieria transcode FILE DIR --video N --starts NS,NS,... [--from SEGMENT]
//!                  --codec h264|h265 [--bitrate B [--rate-control cbr|vbr] | --qp N]
//!                  [--format ts|fmp4] [--offset-ms MS]
//!                  [--api auto|vulkan|vaapi] [--encoder auto|vulkan|vaapi|nvenc]
//!                  [--quality-level L] [--preset p1..p7]
//!                  [--device N] [--scale WxH | --height H] [--filter bilinear|bicubic]
//!                  [--depth 8|10] [--matrix bt709|bt601] [--tonemap sdr|N]
//!                  [--subtitles FILE [--subtitle-stream N] [--fonts DIR]]
//!                  [--audio N [--channels 1|2|6] [--audio-bitrate KBPS]
//!                             [--levels CENTRE,SURROUND,LFE] [--compress OPTIONS]]
//! ```
//!
//! FILE is a Matroska, WebM, MP4 or QuickTime file; `--video` and `--audio` name streams by
//! their place in `pieria probe`'s report. The video is H.264, H.265 or AV1, decoded as
//! `gpu-decode` decodes it ([`video`]): through Vulkan Video where its pictures are processed,
//! which only Vulkan Video's decoders do; otherwise through VA-API where no Vulkan device
//! decodes an H.264 or H.265 stream and a VA-API driver does, and Vulkan Video elsewhere. NVDEC
//! isn't used. `--api vulkan` or `vaapi` names one (VA-API only without processing).
//! `--device` numbers the decoder's devices and the encoder's, each as its
//! interface lists them.
//!
//! **Segments.** Segment n holds the pictures shown from the n-th of `--starts` (nanoseconds on
//! the file's timeline) up to the next; its first picture is the first shown at or after its
//! start, and is encoded as an IDR picture, so each segment decodes on its own. The run starts
//! with segment `--from`: reading starts at the last keyframe shown at or before its start, and
//! pictures before it are decoded and left out. Segments are MPEG-TS (`seg{n}.ts`) or fMP4
//! (`init.mp4`, then `seg{n}.m4s`) as `--format` says, by default MPEG-TS for H.264 and fMP4
//! for H.265 ([`hls`]); each is written under a temporary name and renamed once complete, and
//! `segments.m3u8` lists those finished, each as long as its pictures, ending with
//! `#EXT-X-ENDLIST` when the run is done. Pictures keep their times, moved on by
//! `--offset-ms`; fMP4 with audio needs 1,000 or more, as it can't hold the AAC encoder's first
//! frame before zero (status 2 below that). A segment no picture falls in fails the run
//! (status 5), as a host waiting for it would wait for ever; where decoding stops part way, the
//! segment it was in is neither written nor listed.
//!
//! **Pictures.** `--scale WxH`, `--filter`, `--matrix` and `--tonemap` are `gpu-decode`'s;
//! `--height H` scales to that height and the width ffmpeg's `scale=-2:H` gives (the nearest
//! even number to the width that keeps the shape). The pictures are encoded at `--depth` bits,
//! by default 8 for H.264 and for tone-mapped pictures, else the source's. `--subtitles` burns
//! subtitles in as `gpu-decode` does, timed from the video stream's first picture.
//!
//! **Encoding.** [`encoders`]: `--encoder auto` takes Vulkan Video, or VA-API where Vulkan
//! Video can't encode the settings, only on the GPU that decoded ([`placement`]); `vaapi`,
//! `vulkan` and `nvenc` one alone (NVENC's preset is
//! `--preset`, P4 by default). `--bitrate` (bits per second, or with `k` or `M`) is VBR unless
//! `--rate-control cbr`; without it, QP 23 or `--qp`.
//!
//! **Audio.** With `--audio`, the stream is converted to AAC LC ([`audio`]): folded down to
//! `--channels` (2 by default) with `--levels` where it has more, compressed with `--compress`
//! (`pieria convert`'s options for both), at `--audio-bitrate` kilobits per second (192 up to
//! two channels, 384 above, by default). Each segment holds the audio frames shown before the
//! next segment's first picture.
//!
//! The summary is one line of JSON. Exit status 4 means something here can't be done:
//! another container or codec, no GPU that decodes or encodes it, or audio AAC can't carry.

use std::ffi::OsString;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use pieria_core::{Error, Limits};
use pieria_gpu::decode::Codec;
use pieria_probe::{Container, Details, Report};
use pieria_remux::{File, Start, Tracks};
use serde::Serialize;

use crate::gpu_decode::burn::{self, Script};
use crate::gpu_decode::nvdec::{Api, open_decoder};
use crate::{Failure, USAGE, failure, open, print_json};

mod audio;
mod encode;
mod encoders;
mod hls;
mod options;
mod placement;
mod units;
mod video;

use encode::{Decoded, Encoded, Encoding, Fed};
use encoders::{MOST_PICTURES, VideoCodec};
use options::Options;

/// Pictures decoded ahead of the encoder, and audio frames ahead of the segments.
const PICTURES_AHEAD: usize = 4;
const AUDIO_AHEAD: usize = 512;

/// The summary printed when the run is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Summary {
    /// The decoder's interface and device.
    decode_api: &'static str,
    decoder: String,
    /// The encoder's.
    encode_api: &'static str,
    encoder: String,
    codec: &'static str,
    /// `ts` or `fmp4`.
    format: &'static str,
    width: u32,
    height: u32,
    bit_depth: u8,
    segments: u64,
    pictures: u64,
    video_bytes: u64,
    audio_frames: u64,
    wall_seconds: f64,
}

/// Runs the command on its arguments (those after `transcode`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options::options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let summary = transcode(&options)?;
    print_json(&summary)
}

/// The file read, as `pieria-remux` reads it.
enum Read {
    Matroska(pieria_mkv::Matroska),
    Mp4(pieria_mp4::Movie),
}

impl Read {
    fn file(&self) -> File<'_> {
        match self {
            Self::Matroska(mkv) => File::Matroska(mkv),
            Self::Mp4(movie) => File::Mp4(movie),
        }
    }
}

fn transcode(o: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let limits = Limits::default();
    let source = open(&o.file)?;
    let report = pieria_probe::probe(&source, &limits).map_err(failure)?;
    let read = match report.container {
        Container::Matroska | Container::WebM => {
            Read::Matroska(pieria_mkv::read(&source, &limits).map_err(failure)?)
        }
        Container::Mp4 | Container::QuickTime => {
            Read::Mp4(pieria_mp4::read(&source, &limits).map_err(failure)?)
        }
        _ => return Err(unsupported("transcoding from other than Matroska or MP4")),
    };
    let file = read.file();
    let (stream, codec) = video_stream(&report, o.video)?;
    let Details::Video(details) = &stream.details else {
        return Err(Failure::new(2, "--video names a stream that isn't video"));
    };
    let tracks = Tracks {
        video: stream.id,
        audio: None,
        reorder_frames: details.reorder_frames.unwrap_or(0),
        frame_rate: details.frame_rate.unwrap_or((1, 1)),
        audio_samples: None,
    };
    let start = start(&source, &file, &tracks, o)?;
    let mut processing = o.processing;
    let depth = target_depth(o, details.bit_depth.unwrap_or(8));
    if details.bit_depth != Some(depth) {
        processing.depth = Some(depth);
    }
    if let Some(h) = o.height {
        processing.scale = Some([even_width(details.width, details.height, h), h]);
    }
    let script = script(o, start.as_ref().map(|s| s.1))?;
    let input = video::Input {
        source: &source,
        file: &file,
        stream,
        codec,
        tracks,
        start: start.map(|s| s.0),
    };
    let processed = video::Processing {
        wanted: &processing,
        script: script.as_ref(),
    };
    let zero_ns = audio_zero(&source, &file, &report, o)?;
    let frame_rate = frame_rate(details.frame_rate);
    let offset_ns = o.offset_ms.saturating_mul(1_000_000);
    let hls = hls::Hls::new(&o.dir, (o.from, &o.starts), o.is_fmp4(), offset_ns)?;
    let encoding = Encoding {
        wanted: o.encoder,
        frame_rate,
        gop: gop(&o.starts, o.from, frame_rate),
        colour: colour(details.colour.as_ref(), &processing),
        last: o.starts.len() - 1,
        hls,
        audio: None,
    };
    let (decoded, encoded) = run_threads(o, &input, &processed, encoding, zero_ns)?;
    Ok(Summary {
        decode_api: decoded.0,
        decoder: decoded.1,
        encode_api: encoded.api,
        encoder: encoded.device,
        codec: o.encoder.codec.name(),
        format: if o.is_fmp4() { "fmp4" } else { "ts" },
        width: encoded.size[0],
        height: encoded.size[1],
        bit_depth: encoded.depth,
        segments: encoded.segments,
        pictures: encoded.pictures,
        video_bytes: encoded.video_bytes,
        audio_frames: encoded.audio_frames,
        wall_seconds: started.elapsed().as_secs_f64(),
    })
}

/// Decodes on the calling thread while a thread of its own encodes and writes, and another
/// converts the audio. The decoder is dropped only after the encoding thread has ended: one
/// GPU driver was seen to hang when a device was destroyed on one thread while another thread
/// that used Vulkan ended.
fn run_threads(
    o: &Options,
    input: &video::Input<'_>,
    processing: &video::Processing<'_>,
    mut encoding: Encoding<'_>,
    zero_ns: i64,
) -> Result<((&'static str, String), Encoded), Failure> {
    let limits = Limits::default();
    let (mut gpu, mut va) = (None, None);
    let device = o.encoder.device;
    // As `gpu-decode` chooses: only Vulkan Video's decoders process pictures.
    let api = match o.api {
        Api::Auto if processing.wanted.any() => Api::Vulkan,
        api => api,
    };
    let mut decoder = open_decoder(&mut gpu, &mut va, api, input.codec, device, &limits)
        .map_err(|s| s.failure)?;
    let from_ns = o.starts.get(o.from).copied().unwrap_or(0);
    let (pictures, receive) = mpsc::sync_channel::<Fed>(PICTURES_AHEAD);
    let (back, returned) = mpsc::channel::<Vec<u8>>();
    let (tell, decoded_on) = mpsc::channel::<placement::DecodedOn>();
    let result = thread::scope(|scope| {
        let mut audio_thread = None;
        if let Some(wanted) = &o.audio {
            let (send, frames) = mpsc::sync_channel(AUDIO_AHEAD);
            encoding.audio = Some(audio::Queue::new(frames));
            let file = &o.file;
            let spawned = thread::Builder::new().spawn_scoped(scope, move || {
                audio::produce(file, wanted, (from_ns, zero_ns), &send);
            });
            audio_thread = Some(spawned.map_err(|_| failure(Error::Thread))?);
        }
        let encoder = thread::Builder::new()
            .spawn_scoped(scope, move || {
                encode::run(encoding, (&receive, &decoded_on), &back)
            })
            .map_err(|_| failure(Error::Thread))?;
        let mut cuts = video::Cuts::new(o.starts.clone(), o.from);
        let mut stopped = false;
        let mut out = |frame: &pieria_gpu::decode::Frame<'_>, ns: i64| {
            let Some(segment) = cuts.place(ns) else {
                return Ok(());
            };
            let mut data = returned.try_recv().unwrap_or_default();
            data.clear();
            data.extend_from_slice(frame.data);
            let picture = Decoded {
                depth: depth_of(frame),
                size: frame.size,
                data,
                ns,
                segment,
            };
            pictures.send(Fed::Picture(picture)).map_err(|_| {
                stopped = true;
                std::io::Error::other("the encoder stopped")
            })
        };
        let mut on_device = |on| {
            // The encoder may have stopped already; its failure is given below.
            let _ = tell.send(on);
        };
        let decoded = video::decode(input, &mut decoder, processing, (&mut out, &mut on_device));
        // Only a decode that finished says so: otherwise the encoder writes nothing more.
        if decoded.is_ok() {
            // The encoder may have stopped already; its failure is given below.
            let _ = pictures.send(Fed::End);
        }
        drop(pictures);
        let encoded = encoder.join().map_err(|_| failure(Error::Thread))?;
        if let Some(t) = audio_thread {
            let _ = t.join();
        }
        // Where the encoder stopped first, its failure is the one to give.
        match (decoded, encoded) {
            (Err(_), Err(e)) if stopped => Err(e),
            (Err(d), _) => Err(d),
            (Ok(_), encoded) => encoded,
        }
    });
    let api = decoder.api();
    let name = decoder.device_name().unwrap_or_default().to_owned();
    drop(decoder);
    Ok(((api, name), result?))
}

/// The bit depth of a decoded picture, from its size: two bytes a sample are P010's.
fn depth_of(frame: &pieria_gpu::decode::Frame<'_>) -> u8 {
    let [w, h] = frame.size.map(|v| v as usize);
    let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
    if frame.data.len() >= 2 * samples {
        10
    } else {
        8
    }
}

/// The video stream `--video` names and its decoder's codec.
fn video_stream(report: &Report, index: usize) -> Result<(&pieria_probe::Stream, Codec), Failure> {
    let stream = report
        .streams
        .get(index)
        .ok_or_else(|| Failure::new(2, "--video names a stream the file doesn't have"))?;
    let codec = match stream.codec {
        pieria_probe::Codec::H264 => Codec::H264,
        pieria_probe::Codec::Hevc => Codec::H265,
        pieria_probe::Codec::Av1 => Codec::Av1,
        _ => {
            return Err(unsupported(
                "transcoding video other than H.264, H.265 or AV1",
            ));
        }
    };
    Ok((stream, codec))
}

/// Where reading starts for a run from a later segment: the last keyframe shown at or before
/// its start, and that keyframe's time in nanoseconds. None from the first segment, or where no
/// keyframe comes before it.
fn start(
    source: &std::fs::File,
    file: &File<'_>,
    tracks: &Tracks,
    o: &Options,
) -> Result<Option<(Start, i64)>, Failure> {
    if o.from == 0 {
        return Ok(None);
    }
    let limits = Limits::default();
    let at = o.starts.get(o.from).copied().unwrap_or(0);
    let list = pieria_probe::keyframes(source, &limits, Some(o.video)).map_err(failure)?;
    let Some(keyframe) = list.keyframes.iter().rev().find(|k| k.pts_ns <= at) else {
        return Ok(None);
    };
    let (clock, _) = pieria_remux::clocks(file, tracks).map_err(failure)?;
    let ticks = hls::ticks(keyframe.pts_ns, clock.timescale);
    let start =
        pieria_remux::start_at(source, file, tracks.video, ticks, &limits).map_err(failure)?;
    let first = list.keyframes.first().map_or(0, |k| k.pts_ns);
    Ok(Some((start, keyframe.pts_ns.saturating_sub(first))))
}

/// The bit depth to encode at: `--depth`, or 8 for H.264 and tone-mapped pictures, else the
/// source's.
fn target_depth(o: &Options, source: u8) -> u8 {
    match (o.depth, o.encoder.codec) {
        (Some(d), _) => d,
        (None, VideoCodec::H264) => 8,
        (None, VideoCodec::H265) if o.processing.tonemap.is_some() => 8,
        (None, VideoCodec::H265) => {
            if source > 8 {
                10
            } else {
                8
            }
        }
    }
}

/// The width ffmpeg's `scale=-2:H` gives a `width` by `height` picture scaled to `to` high: the
/// even number nearest to the width that keeps its shape.
fn even_width(width: u32, height: u32, to: u32) -> u32 {
    let exact = u64::from(width) * u64::from(to);
    let pairs = (exact + u64::from(height)) / (2 * u64::from(height.max(1)));
    u32::try_from(pairs * 2).unwrap_or(u32::MAX).max(2)
}

/// The subtitles to burn in, timed from the video's first picture: `offset_ns` is how far the
/// keyframe reading starts at comes after the stream's first.
fn script(o: &Options, offset_ns: Option<i64>) -> Result<Option<Script>, Failure> {
    let Some(file) = &o.subtitles else {
        return Ok(None);
    };
    let same = crate::gpu_decode::same_file(file, &o.file);
    let streams = burn::Streams {
        subtitles: o.subtitle_stream,
        video: same.then_some(o.video),
    };
    let limits = Limits::default();
    let mut script = Script::read_stream(file, streams, o.fonts.as_ref(), &limits)?;
    script.offset_ns = offset_ns.unwrap_or(0);
    Ok(Some(script))
}

/// When the audio stream's first sample is shown: a Matroska track's first block's time; in an
/// MP4 file, where its empty edits end ([`empty_edits_ns`]), as `pieria-audio` decodes from the
/// first edit that shows media and the video's times include the empty edits.
fn audio_zero(
    source: &std::fs::File,
    file: &File<'_>,
    report: &Report,
    o: &Options,
) -> Result<i64, Failure> {
    let Some(wanted) = &o.audio else {
        return Ok(0);
    };
    let stream = report
        .streams
        .get(wanted.stream)
        .filter(|s| matches!(s.details, Details::Audio(_)))
        .ok_or_else(|| Failure::new(2, "--audio names a stream that isn't audio"))?;
    let mkv = match file {
        File::Matroska(mkv) => mkv,
        File::Mp4(movie) => {
            let track = movie.tracks.iter().find(|t| u64::from(t.id) == stream.id);
            return Ok(track.map_or(0, |t| empty_edits_ns(&t.edits, movie.timescale)));
        }
        File::Avi(..) => return Ok(0),
    };
    let limits = Limits::default();
    let first = pieria_mkv::first_frames(source, mkv, &[stream.id], 1, &limits).map_err(failure)?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(1_000_000);
    Ok(first
        .first()
        .map_or(0, |f| f.timestamp.saturating_mul(scale)))
}

/// How long an MP4 track's leading empty edits last, in nanoseconds: `edits`' durations are in
/// ticks of the movie's `timescale`.
fn empty_edits_ns(edits: &[pieria_mp4::Edit], timescale: u32) -> i64 {
    let ticks: u64 = edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let ns = u128::from(ticks) * 1_000_000_000 / u128::from(timescale.max(1));
    i64::try_from(ns).unwrap_or(i64::MAX)
}

/// The colour of the pictures encoded, as the container describes it: BT.709 where tone-mapped,
/// else the source's with the matrix `--matrix` names; none where the source says nothing.
fn colour(
    source: Option<&pieria_probe::Colour>,
    processing: &crate::gpu_decode::process::Wanted,
) -> Option<([u8; 3], bool)> {
    if processing.tonemap.is_some() {
        return Some(([1, 1, 1], false));
    }
    let c = source?;
    let matrix = match processing.matrix {
        Some(pieria_gpu::picture::Matrix::Bt709) => 1,
        Some(pieria_gpu::picture::Matrix::Bt601) => 6,
        Some(pieria_gpu::picture::Matrix::Bt2020) => 9,
        None => c.matrix,
    };
    let codes = [c.primaries, c.transfer, matrix];
    (codes != [2, 2, 2]).then_some((codes, c.full_range.unwrap_or(false)))
}

/// The frame rate the encoder is told, as `[numerator, denominator]`: the stream's, or 24 a
/// second where it gives none.
fn frame_rate(rate: Option<(u64, u64)>) -> [u32; 2] {
    let fit = |v: u64| u32::try_from(v).ok().filter(|&v| v > 0);
    rate.and_then(|(n, d)| Some([fit(n)?, fit(d)?]))
        .unwrap_or([24, 1])
}

/// The most pictures one encoder call takes: the longest segment's, with two to spare, at
/// least one, at most [`MOST_PICTURES`].
fn gop(starts: &[i64], from: usize, [num, den]: [u32; 2]) -> u32 {
    let longest = starts
        .iter()
        .skip(from)
        .zip(starts.iter().skip(from + 1))
        .map(|(a, b)| b.saturating_sub(*a))
        .max()
        .unwrap_or(6_000_000_000);
    let pictures = i128::from(longest) * i128::from(num) / (i128::from(den.max(1)) * 1_000_000_000);
    u32::try_from(pictures + 2)
        .unwrap_or(MOST_PICTURES)
        .clamp(1, MOST_PICTURES)
}

fn unsupported(what: &'static str) -> Failure {
    failure(Error::Unsupported { at: 0, what })
}

#[cfg(test)]
mod gpu_tests;
#[cfg(test)]
mod tests;
