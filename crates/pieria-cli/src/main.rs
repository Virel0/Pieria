//! The `pieria` command, which Melete and other hosts run: it describes a media file as JSON on
//! standard output.
//!
//! `pieria probe FILE` prints the file's [`Report`](pieria_probe::Report) as one line of JSON,
//! in the shape `pieria_probe`'s types give with their `serde` feature, so a host can read it
//! back into the same types. `pieria identify FILE [--full]` says what a file really is (see
//! [`identify`]). `pieria keyframes FILE [STREAM]` prints a video stream's
//! [`KeyframeList`](pieria_probe::KeyframeList) the same way: the stream at that place in the
//! report's streams, or the first video stream. `probe-source`, `keyframes-source`,
//! `segment-source`, `init-source`, `fragment-source`, `transcode-source` and `subtitles-source` ask the host
//! for the bytes they need over standard input and output (see [`ranges`]).
//! `pieria check FILE` and `check-source` look at a file once, within limits on bytes and time, and
//! say what its tracks hold (see [`check`]).
//! `book-source` also checks the tag area before returning a report through these pipes.
//! `pieria packets FILE [STREAM] [--intervals SPEC]` prints one stream's packets within stretches of
//! time (see [`packets`]). `pieria remux FILE DIR ...` copies a video and
//! an audio stream into HLS segments in a folder (see [`remux`]), and `pieria remux FILE OUT
//! --format mkv` chosen streams into a Matroska file (see [`remux::matroska`]). `pieria loudness [--threads N]
//! FILE [STREAM]` measures an audio stream's loudness (see [`loudness`]), and `pieria pcm FILE
//! --format s16le|f32le` writes an audio stream, or a window of it, as raw PCM (see [`pcm`]).
//! `pieria convert FILE
//! OUT --to alac` writes the first audio stream as ALAC in an M4A file (see [`convert`]), and
//! `--to eac3` or `--to ac3` an audio stream as E-AC-3 or AC-3, raw or in MP4 (see [`encode`]),
//! and `--to mp3` the first audio stream as an MP3 file (see [`mp3`]), `--to opus` as an Ogg
//! Opus file (see [`opus`]), and `--to flac` as a FLAC file (see [`convert::flac`]); with
//! `--copy-tags`, they copy the source's tags. `pieria gpu` describes the
//! machine's GPUs and their video codec operations (see [`gpu`]), with exit statuses of its own,
//! and `pieria gpu-encode` encodes raw pictures to H.264, H.265 or AV1 on a GPU (see
//! [`gpu_encode`]); `pieria gpu-decode` decodes H.264, H.265 or AV1 to raw pictures on one, through Vulkan Video,
//! VA-API or NVDEC (see [`gpu_decode`]), and `pieria decode` MPEG-2 or H.264 video on the
//! processor (see [`decode`]).
//! `pieria nvenc-encode` encodes raw pictures to H.264, H.265 or AV1 with NVIDIA's NVENC, for
//! measuring (see [`nvenc`]). `pieria ssim REFERENCE COPY --width W --height H --format FORMAT`
//! scores raw frames against their source with SSIM (see [`ssim`]), and `pieria nmr REFERENCE
//! COPY --channels C --rate HZ` raw audio with a noise-to-mask ratio and SNR (see [`nmr`]).
//! `pieria transcode FILE DIR ...` decodes a video stream on the GPU, processes and encodes it
//! there again, converts an audio stream to AAC, FLAC or ALAC or copies it, and writes HLS
//! segments (see [`transcode`]).
//! `pieria subtitles FILE [STREAM] --pictures DIR` saves a picture subtitle stream's pictures as
//! PNG files and lists them (see [`pictures`]).
//! `pieria trickplay FILE DIR --width W` makes seek-bar previews from a video's keyframes, tiled
//! into JPEG sheets (see [`trickplay`]), and `pieria black-frames FILE` measures how much of each
//! second's picture is black over a window of a video (see [`black_frames`]); both decode on a
//! GPU, or MPEG-2, MPEG-4 Part 2 and VP8, where asked or without a GPU H.264, H.265 and AV1, and where no GPU decodes
//! it VP9, on the processor ([`stills`]).
//!
//! Without `--threads`, `loudness`, `silence`, `convert`, `decode`, `ssim`, `nmr`, and
//! `trickplay` and `black-frames` on MPEG-2 and MPEG-4 Part 2, work on as many threads as the machine has cores
//! free when they start (`Threads::free`), so a job takes every core of an idle machine and fewer
//! when other work is running; `loudness` takes at most 4, as its measuring bounds it. Where the
//! system doesn't report free processors (no `/proc`), `Threads::free` gives what the processor
//! offers, at most 4, and MPEG-2 and MPEG-4 Part 2 decode on up to 8. H.264 and H.265 decoded on
//! the processor take what ffmpeg's decoders take instead: one more than the processors offered,
//! at most 16, and 1 on one processor, whatever else is running (`pieria_h264::default_threads`,
//! `pieria_hevc::default_threads`), AV1 and VP9 the same but at most 12
//! (`pieria_av1dec::default_threads`, `pieria_vp9::default_threads`), and VP8 at most 8
//! (`pieria_vp8::default_threads`): H.264 in
//! `decode`, and all five in `gpu-decode`, `transcode`, `trickplay` and `black-frames` (H.264 at
//! most 3 in `trickplay` and 11 in `black-frames`, and VP9 8 in both, as more hold memory for little
//! time) wherever
//! they decode it there, with `--api cpu` or with `auto` on a machine with no GPU interface
//! or, for VP9, none that decodes it, and for VP8 always (`gpu-decode` and `transcode` take no `--threads`, so always). A host that runs them in the
//! background should also start them at a low priority (`docs/decisions/threads.md`). `--threads N`
//! sets the count, and `--threads 1` runs the job on one thread. `remux` starts at most one thread
//! beside its own, to read ahead, and four to convert audio, whatever `--threads` says, so it
//! doesn't measure.
//!
//! Before it reads anything, the command locks itself in: no files but those its arguments name, no
//! network, no programs (see [`locked`]). `pieria lock` prints which parts of that are on here, and
//! `--require-lock` before a command refuses to run it unless all are.
//!
//! The exit status says what went wrong, so a host can tell a file it should give to another
//! tool from one nothing can read:
//! - 0: done;
//! - 2: the arguments weren't understood;
//! - 3: the file couldn't be read: missing, not allowed, or a read failed;
//! - 4: not something Pieria describes: an unknown container, or a feature Pieria doesn't handle;
//!   or a thread the job needed couldn't be started, which another tool may not suffer;
//! - 5: a file Pieria reads, but damaged, cut short, or past Pieria's limits;
//! - 1: the output couldn't be written;
//! - 6: `--require-lock` was given and part of the lock isn't on.
//!
//! A one-line message on standard error says what happened, never the file's path or anything
//! the file contains.

#![forbid(unsafe_code)]

mod aac;
mod audio_check;
mod black_frames;
mod check;
mod convert;
mod cut;
mod decode;
mod encode;
mod ending;
mod fonts;
mod gpu;
mod gpu_decode;
mod gpu_encode;
mod identify;
mod input;
mod level;
mod locked;
mod loudness;
mod m4a;
mod mp3;
mod nmr;
mod nvenc;
mod opus;
mod packets;
mod pcm;
mod pictures;
mod ranges;
mod remux;
mod silence;
mod ssim;
mod stills;
mod subtitles;
#[cfg(test)]
mod testing;
mod tracks;
mod transcode;
mod trickplay;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

use pieria_core::{Error, Limits};

const USAGE: &str = "usage: pieria probe FILE
       pieria identify FILE [--full]
       pieria keyframes FILE [STREAM]
       pieria packets FILE [STREAM] [--intervals START%END,...]
       pieria check [--max-bytes N] [--max-ms N] FILE
       pieria check-source [--max-bytes N] [--max-ms N]
       pieria probe-source
       pieria book-source
       pieria keyframes-source [STREAM]
       pieria keyframes-source STREAM --avc-idr
       pieria schedule-source 0 1 --m2ts-hevc-window
       pieria init-source 0 1 --m2ts-hevc-window
       pieria fragment-source 0 1 first|START_NS end|END_NS SEQUENCE --m2ts-hevc-window
       pieria schedule-source 0 1 --m2ts-window
       pieria segment-source 0 1 first|START_NS end|END_NS --m2ts-window
       pieria keyframes-source 0 --m2ts-avc
       pieria segment-source 0 1 first|START_NS end|END_NS --m2ts-avc
       pieria subtitles-source STREAM --to webvtt [--mp4-timeline]
       pieria segment-source VIDEO AUDIO|aac:INDEX|aac51:INDEX|none first|START_NS end|END_NS
       pieria init-source VIDEO AUDIO|aac:INDEX|aac51:INDEX|none [--dolby-vision|--dolby-vision-81|--dolby-vision-base]
       pieria fragment-source VIDEO AUDIO|aac:INDEX|aac51:INDEX|none first|START_NS end|END_NS SEQUENCE [--dolby-vision|--dolby-vision-81|--dolby-vision-base]
       pieria subtitles FILE [STREAM] --to webvtt|ass|original
       pieria subtitles FILE [STREAM] --pictures DIR
       pieria fonts FILE [DIR]
       pieria loudness [--threads N] FILE [STREAM]
       pieria loudness [--threads N] --album FILE...
       pieria pcm FILE [STREAM] --format s16le|f32le [--from SECONDS] [--duration SECONDS]
                  [--channels 1|2] [--rate HZ] [--loudness]
       pieria level FILE OUT --gain DB --true-peak DBTP [--bitrate KBPS] [--rate HZ]
                    [--threads N]
       pieria audio-check [--start-ms N] [--duration-ms N] FILE [STREAM]
       pieria silence [--threads N] [--noise LEVEL] [--duration SECONDS] FILE [STREAM]
       pieria convert [--threads N] FILE OUT --to alac [--channels 1|2|6]
                      [--levels CENTRE,SURROUND,LFE] [--compress OPTIONS] [--copy-tags]
                      [--tag KEY=VALUE]...
       pieria convert [--threads N] FILE OUT --to flac [--channels 1|2] [--copy-tags]
                      [--tag KEY=VALUE]...
       pieria convert [--threads N] FILE OUT --to eac3|ac3 [--stream N] [--bitrate KBPS]
                      [--dialnorm DB] [--format raw|mp4]
       pieria convert [--threads N] FILE OUT --to mp3 [--bitrate KBPS] [--channels 1|2]
                      [--copy-tags] [--tag KEY=VALUE]...
       pieria convert [--threads N] FILE OUT --to aac [--bitrate KBPS | --quality Q]
                      [--channels 1|2] [--format m4a|adts] [--copy-tags] [--tag KEY=VALUE]...
       pieria convert [--threads N] FILE OUT --to opus [--bitrate KBPS] [--channels 1|2]
                      [--copy-tags] [--tag KEY=VALUE]...
       pieria remux FILE DIR --video N [--audio N] --starts NS,NS,... [--from SEGMENT]
                    [--format fmp4|ts] [--offset-ms MS] [--dolby-vision] [--dolby-vision-81]
                    [--audio-codec copy|aac|flac|alac] [--channels 1|2|6]
                    [--audio-bitrate KBPS]
                    [--levels CENTRE,SURROUND,LFE] [--compress OPTIONS] [--threads N]
       pieria remux FILE DIR --audio N --starts NS,NS,... [--from SEGMENT] [--format ts]
                    [--offset-ms MS]
       pieria remux FILE OUT --format mkv [--streams N,N,...]
       pieria gpu
       pieria gpu-encode IN OUT --width W --height H --fps N/D --codec h264|h265|av1
                         [--qp N | --bitrate B [--rate-control cbr|vbr]] [--quality-level L]
                         [--device N] [--gop N] [--pixel-format nv12|yuv420p|p010]
                         [--api vulkan|vaapi]
       pieria gpu-decode IN -o OUT [--device N] [--api auto|vulkan|vaapi|nvdec|cpu]
                         [--video-stream N] [--scale WxH] [--filter bilinear|bicubic]
                         [--depth 8|10] [--matrix bt709|bt601] [--tonemap sdr|N]
                         [--subtitles FILE [--subtitle-stream N] [--fonts DIR]
                                          [--subtitle-offset SECONDS]]
       pieria transcode-source [--batch-reads] --video N --starts NS,NS,... [--from SEGMENT]
                        --codec h264|h265|av1 [--audio N --audio-codec copy] [...]
       pieria transcode FILE DIR --video N --starts NS,NS,... [--from SEGMENT]
                        --codec h264|h265|av1
                        [--bitrate B [--rate-control cbr|vbr] | --qp N | --quality N]
                        [--format ts|fmp4] [--offset-ms MS]
                        [--api auto|vulkan|vaapi|nvdec|cpu]
                        [--encoder auto|vulkan|vaapi|nvenc|cpu]
                        [--quality-level L] [--speed usual|live]
                        [--preset p1..p7] [--device N] [--scale WxH | --height H]
                        [--filter bilinear|bicubic] [--depth 8|10] [--matrix bt709|bt601]
                        [--tonemap sdr|N] [--deinterlace marked]
                        [--subtitles FILE [--subtitle-stream N] [--fonts DIR]]
                        [--audio N [--audio-codec aac|copy|flac|alac]
                                   [--channels 1|2|6] [--audio-bitrate KBPS]
                                   [--levels CENTRE,SURROUND,LFE] [--compress OPTIONS]]
       pieria transcode FILE OUT --video N --format mp4|mkv --codec h264|h265|av1 [...]
       pieria decode IN -o OUT [--threads N]
       pieria nvenc-encode IN OUT --width W --height H --fps N[/D] --codec h264|h265|av1
                    [--qp N | --bitrate B [--rate-control cbr|vbr]] [--device N] [--gop N]
                    [--pixel-format nv12|yuv420p|p010] [--preset p1..p7]
                    [--tuning high-quality|low-latency|ultra-low-latency] [--lookahead N]
                    [--aq] [--frames N]
       pieria trickplay FILE DIR --width W [--height H] [--interval SECONDS] [--columns N]
                        [--rows N] [--stream N] [--api auto|vulkan|vaapi|nvdec|cpu]
                        [--threads N]
       pieria black-frames FILE [STREAM] [--start SECONDS] [--length SECONDS]
                           [--threshold LEVEL] [--width W]
                           [--api auto|vulkan|vaapi|nvdec|cpu] [--threads N]
       pieria ssim [--threads N] [--window gaussian|8x8] --width W --height H
                   --format yuv420p|yuv420p10le|nv12|p010 REFERENCE COPY
       pieria nmr [--threads N] [--delay SAMPLES] --channels C --rate HZ REFERENCE COPY
       pieria licences
       pieria lock
       pieria --version
       pieria --require-lock COMMAND ...

For a stereo downmix with Melete's levels, AUDIO can be aac-mix51:INDEX or
aac-mix71:INDEX for the corresponding TrueHD or DTS-HD MA source bed.
DTS-HD MA also accepts aac-mix30:INDEX for three front speakers and
aac-mixquad:INDEX for quad(side), both producing stereo AAC.
For 7.1 AAC, init-source and fragment-source also accept aac71:INDEX for AUDIO.
";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (required, args) = match args.as_slice() {
        [flag, rest @ ..] if flag == "--require-lock" => (true, rest),
        rest => (false, rest),
    };
    ending::own_process();
    let ran = locked::enter(args, required).and_then(|()| run(args));
    locked::leave();
    let status = ran.map_or_else(
        |failure| {
            // Nothing more can be done if standard error can't be written either.
            let _ = writeln!(io::stderr().lock(), "pieria: {}", failure.message);
            failure.code
        },
        |()| 0,
    );
    ending::end(status);
    ExitCode::from(status)
}

/// Why the command stopped: its exit status and a message for standard error.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    code: u8,
    message: String,
    /// Whether a VA-API driver stopped it, or refused, or NVDEC's pictures can't stay on the GPU.
    driver: bool,
}

impl Failure {
    pub(crate) fn new(code: u8, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            driver: false,
        }
    }

    /// One a VA-API driver gave cause for, or pictures kept on an NVIDIA GPU, where `driver` says so.
    pub(crate) fn by_driver(self, driver: bool) -> Self {
        Self { driver, ..self }
    }
}

/// A stream's index as given on the command line.
fn index(stream: &OsString) -> Result<usize, Failure> {
    stream
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or(Failure::new(2, USAGE.trim_end()))
}

fn run(args: &[OsString]) -> Result<(), Failure> {
    match args {
        [command, file] if command == "probe" => probe(file),
        [command, rest @ ..] if command == "identify" => identify::run(rest),
        [command, rest @ .., option]
            if command.to_str().is_some_and(|v| v.ends_with("-source"))
                && matches!(
                    option.to_str(),
                    Some("--m2ts-avc" | "--m2ts-window" | "--m2ts-hevc-window")
                ) =>
        {
            ranges::m2ts_job(command, rest, option)
        }
        [command, rest @ ..]
            if command == "segment-source"
                || command == "init-source"
                || command == "fragment-source" =>
        {
            let request =
                remux::segment::parse(command, rest).ok_or(Failure::new(2, USAGE.trim_end()))?;
            ranges::run(ranges::Job::Segment(request))
        }
        [command, rest @ ..] if command == "check" => check::run(rest),
        [command, rest @ ..] if command == "check-source" => check::host(rest),
        [command] if command == "book-source" => ranges::run(ranges::Job::Book),
        [command] if command == "probe-source" => ranges::run(ranges::Job::Probe),
        [command] if command == "keyframes-source" => ranges::run(ranges::Job::Keyframes(None)),
        [command, stream, option] if command == "keyframes-source" && option == "--avc-idr" => {
            ranges::run(ranges::Job::AvcIdrs(index(stream)?))
        }
        [command, stream] if command == "keyframes-source" => {
            ranges::run(ranges::Job::Keyframes(Some(index(stream)?)))
        }
        [command, stream, option, format, rest @ ..]
            if command == "subtitles-source" && option == "--to" && format == "webvtt" =>
        {
            let timeline = match rest {
                [] => tracks::Timeline::Media,
                [flag] if flag == "--mp4-timeline" => tracks::Timeline::Movie,
                _ => return Err(Failure::new(2, USAGE.trim_end())),
            };
            ranges::run(ranges::Job::Subtitles(index(stream)?, timeline))
        }
        [command, file] if command == "keyframes" => keyframes(file, None),
        [command, file, stream] if command == "keyframes" => keyframes(file, Some(index(stream)?)),
        [command, rest @ ..] if command == "packets" => packets::run(rest),
        [command, rest @ ..] if command == "subtitles" => subtitles::run(rest),
        [command, file] if command == "fonts" => fonts::run(file, None),
        [command, file, dir] if command == "fonts" => fonts::run(file, Some(dir)),
        [command, rest @ ..] if command == "loudness" => loudness::run(rest),
        [command, rest @ ..] if command == "audio-check" => audio_check::run(rest),
        [command, rest @ ..] if command == "silence" => silence::run(rest),
        [command, rest @ ..] if command == "pcm" => pcm::run(rest),
        [command, rest @ ..] if command == "level" => level::run(rest),
        [command, rest @ ..] if command == "convert" && encode::wanted(rest) => encode::run(rest),
        [command, rest @ ..] if command == "convert" && mp3::wanted(rest) => mp3::run(rest),
        [command, rest @ ..] if command == "convert" && aac::wanted(rest) => aac::run(rest),
        [command, rest @ ..] if command == "convert" && opus::wanted(rest) => opus::run(rest),
        [command, rest @ ..] if command == "convert" && convert::flac::wanted(rest) => {
            convert::flac::run(rest)
        }
        [command, rest @ ..] if command == "convert" => convert::run(rest),
        [command, rest @ ..] if command == "remux" && remux::matroska::wanted(rest) => {
            remux::matroska::run(rest)
        }
        [command, rest @ ..] if command == "remux" => {
            let options = remux::options(rest).ok_or(Failure::new(2, USAGE.trim_end()))?;
            remux::remux(&options)
        }
        [command] if command == "gpu" => gpu::run(),
        [command, rest @ ..] if command == "gpu-encode" => gpu_encode::run(rest),
        [command, rest @ ..] if command == "gpu-decode" => gpu_decode::run(rest),
        [command, rest @ ..] if command == "decode" => decode::run(rest),
        [command, rest @ ..] if command == "transcode" => transcode::run(rest),
        [command, rest @ ..] if command == "transcode-source" => transcode::host(rest),
        [command, rest @ ..] if command == "nvenc-encode" => nvenc::run(rest),
        [command, rest @ ..] if command == "trickplay" => trickplay::run(rest),
        [command, rest @ ..] if command == "black-frames" => black_frames::run(rest),
        [command, rest @ ..] if command == "ssim" => ssim::run(rest),
        [command, rest @ ..] if command == "nmr" => nmr::run(rest),
        [command] if command == "lock" => print_json(&locked::report()),
        [command] if command == "licences" => write_out(|out| licences(out)),
        [flag] if flag == "--version" => {
            write_out(|out| writeln!(out, "pieria {}", env!("CARGO_PKG_VERSION")))
        }
        [flag] if flag == "--help" || flag == "-h" => {
            write_out(|out| out.write_all(USAGE.as_bytes()))
        }
        _ => Err(Failure::new(2, USAGE.trim_end())),
    }
}

/// The notices of the libraries linked in and of the headers translated into Pieria's sources, as
/// `release/notices.py` collects them.
const LINKED: &str = include_str!("licences/linked.txt");

/// Writes the notices of what is built into the program under its own licence: the font
/// burned-in subtitles fall back to, under the SIL Open Font License 1.1, and the libraries.
fn licences(out: &mut impl Write) -> io::Result<()> {
    writeln!(
        out,
        "Noto Sans Regular 2.015 is built in to draw burned-in subtitles. Its notice and licence:"
    )?;
    writeln!(out)?;
    out.write_all(pieria_ass::BUILT_IN_FONT_LICENCE.as_bytes())?;
    write!(out, "\n{LINKED}")
}

/// Describes the file at `path` and prints its report.
fn probe(path: &OsString) -> Result<(), Failure> {
    let file = open(path)?;
    let report = pieria_probe::probe(&file, &Limits::default()).map_err(failure)?;
    print_json(&report)
}

/// Lists the keyframes of a video stream in the file at `path` and prints them.
fn keyframes(path: &OsString, stream: Option<usize>) -> Result<(), Failure> {
    let file = open(path)?;
    let list = pieria_probe::keyframes(&file, &Limits::default(), stream).map_err(failure)?;
    print_json(&list)
}

/// Opens the output `path` with `options`, then runs `write` on it. If that fails, the output
/// is removed again, so a failed conversion leaves no file behind; but only a regular file this
/// run created. Whatever was at `path` before (a file, a device such as `/dev/null`, a FIFO)
/// is left where it is.
pub(crate) fn write_output<T>(
    path: &OsString,
    options: &std::fs::OpenOptions,
    write: impl FnOnce(std::fs::File) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let cant = |e: io::Error| Failure::new(1, format!("can't create the output: {}", e.kind()));
    // Created new where nothing was there, so that "this run created it" holds even if
    // something appears at the path meanwhile; that is then opened as it is.
    let path = std::path::Path::new(path);
    let fresh = locked::create_new(path, options);
    let (file, created) = match fresh {
        Ok(file) => (file, true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            (options.open(path).map_err(cant)?, false)
        }
        Err(e) => return Err(cant(e)),
    };
    let regular = file.metadata().is_ok_and(|m| m.is_file());
    let written = write(file);
    if written.is_err() && created && regular {
        // Nothing useful can be done if this fails too: the conversion's own failure is reported.
        let _ = locked::remove_file(path);
    }
    written
}

pub(crate) fn open(path: &OsString) -> Result<std::fs::File, Failure> {
    locked::open(path).map_err(|e| Failure::new(3, format!("can't open the file: {}", e.kind())))
}

pub(crate) fn print_json(value: &impl serde::Serialize) -> Result<(), Failure> {
    write_out(|out| {
        serde_json::to_writer(&mut *out, value).map_err(io::Error::from)?;
        writeln!(out)
    })
}

/// The exit status and message for an error from Pieria's readers.
pub(crate) fn failure(e: Error) -> Failure {
    let code = match e {
        Error::Read { .. } => 3,
        Error::Unsupported { .. } | Error::Thread => 4,
        _ => 5,
    };
    Failure::new(code, e.to_string())
}

/// Writes to standard output, mapping a failure (such as a closed pipe) to exit status 1.
pub(crate) fn write_out(
    write: impl FnOnce(&mut io::StdoutLock<'_>) -> io::Result<()>,
) -> Result<(), Failure> {
    let mut out = io::stdout().lock();
    write(&mut out)
        .and_then(|()| out.flush())
        .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind())))
}

#[cfg(test)]
mod tests;
