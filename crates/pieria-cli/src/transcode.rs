//! `pieria transcode`: decodes a video stream on the GPU, processes its pictures there (scaling,
//! tone mapping, burned-in subtitles), encodes them again on the GPU, converts an audio stream
//! to AAC, FLAC or ALAC or copies it, and writes HLS segments, as Melete's transcode job has
//! ffmpeg do.
//!
//! ```text
//! pieria transcode FILE DIR --video N --starts NS,NS,... [--from SEGMENT]
//!                  --codec h264|h265|av1 [--bitrate B [--rate-control cbr|vbr] | --qp N]
//!                  [--format ts|fmp4] [--offset-ms MS]
//!                  [--api auto|vulkan|vaapi|nvdec|cpu] [--encoder auto|vulkan|vaapi|nvenc|cpu]
//!                  [--quality-level L] [--speed usual|live] [--preset p1..p7]
//!                  [--device N] [--scale WxH | --height H] [--filter bilinear|bicubic]
//!                  [--depth 8|10] [--matrix bt709|bt601] [--tonemap sdr|N] [--deinterlace marked]
//!                  [--subtitles FILE [--subtitle-stream N] [--fonts DIR]]
//!                  [--audio N [--audio-codec aac|copy|flac|alac]
//!                             [--channels 1|2|6] [--audio-bitrate KBPS]
//!                             [--levels CENTRE,SURROUND,LFE] [--compress OPTIONS]]
//! pieria transcode FILE OUT --video N --format mp4|mkv --codec h264|h265|av1 [...]
//! ```
//!
//! FILE is a Matroska, WebM, MP4 or QuickTime file, a transport or program stream, or an AVI or ASF file; `--video` and `--audio` name streams by
//! their place in `pieria probe`'s report. The video is H.264, H.265, AV1, VC-1, VP8, VP9 or MPEG-2, decoded
//! as `gpu-decode` decodes it ([`video`]): through Vulkan Video where its pictures are
//! processed; otherwise through VA-API where no Vulkan device decodes an H.264 or H.265 stream
//! and a VA-API driver does, and Vulkan Video elsewhere; H.264, H.265 and AV1 on the processor
//! where the machine has no GPU interface at all; H.264 of the kinds no GPU takes
//! ([`cpu::deep`]) always on it, and MPEG-2 but through VA-API where its driver encodes it and
//! takes the stream, or NVDEC as below, their pictures processed on the encoder's GPU's Vulkan device;
//! VP9 through a driver it was seen to decode exactly through, as `gpu-decode` chooses one, or
//! else on the processor; VP8 always on the processor;
//! VC-1's Advanced profile through NVDEC where NVIDIA's libraries load ([`vc1`]); AV1, H.264,
//! H.265, VP9 and MPEG-2 (its Main and Simple profiles) through NVDEC first with `--encoder nvenc`,
//! where their pictures can stay on the GPU. `--api vulkan`, `vaapi`, `nvdec` or `cpu` names one.
//! With `--api vaapi --encoder vaapi`, H.264 and H.265 may change bit depth or scale to
//! even dimensions on the driver. Other explicit VA-API decoding is unprocessed.
//! The processor decodes H.264, H.265, AV1, VP8 and VP9, NVDEC
//! AV1, H.264, H.265, MPEG-2, VC-1 and VP9, its pictures processed on the same GPU's Vulkan device.
//! With `--deinterlace marked`, what may be interlaced is decoded on the processor and made whole there.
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
//! (status 5, or 4 where a transport stream's clock jumped past it), as a host waiting for it would
//! wait for ever; where decoding stops part way, the
//! segment it was in is neither written nor listed.
//!
//! **Whole files.** With `--format mp4` or `mkv`, OUT is one file and `--starts`, `--from` and
//! `--offset-ms` aren't taken: a new segment, with an IDR picture, starts at the first picture
//! 6 s or more after the last one's first, as Melete forces keyframes. MP4 ([`mp4`]) has its
//! movie box before the samples, as ffmpeg's `+faststart` writes it; Matroska ([`matroska`]),
//! from a Matroska file only, keeps every audio and subtitle track, attachment, chapter and tag
//! of the source and takes no `--audio`.
//!
//! **Pictures.** `--scale WxH`, `--filter`, `--matrix` and `--tonemap` are `gpu-decode`'s;
//! `--height H` scales to that height and the width ffmpeg's `scale=-2:H` gives (the nearest
//! even number to the width that keeps the shape); pictures of an odd width or height, which no
//! encoder here takes, are scaled to the even one below without either. Pictures the file says to
//! show turned by quarter turns or mirrored are encoded upright, and every size asked for is the
//! upright picture's ([`turning`]); other angles are status 4. The pictures are encoded at `--depth` bits,
//! by default 8 for H.264 and for tone-mapped pictures, else the source's. `--subtitles` burns
//! subtitles in as `gpu-decode` does, timed from the video stream's first picture. In builds with
//! `dolby-vision-5`, `--dolby-vision 5` takes profile 5 as `gpu-decode` does.
//!
//! **Encoding.** [`encoders`]: `--encoder auto` takes Vulkan Video, or VA-API where Vulkan
//! Video can't encode the settings, only on the GPU that decoded ([`placement`]), or after
//! decoding on the processor on the GPU `--device` numbers, or else the first that lists
//! encoding of the codec and opens for the settings, settled before decoding starts; `vaapi`,
//! `vulkan` and `nvenc` one alone (NVENC's preset is
//! `--preset`, P4 by default). `cpu` is the processor's, for H.264 at 8 bits and H.265 and AV1 at 8 or 10
//! ([`encode::processor`]), which `auto` takes where no GPU's is usable. What decodes on the
//! processor for it is scaled, changed from 10 bits to 8, given another matrix and burned into there
//! too, and tone-mapped there where no Vulkan GPU is. `--bitrate` (bits per second, or with `k` or `M`) is VBR unless
//! `--rate-control cbr`; without it, QP 23 or `--qp`. AV1 (`--codec av1`) goes to the
//! processor with `--encoder cpu` or through Vulkan Video with `--encoder vulkan`, in fMP4, MP4 or Matroska, its `--qp`
//! the quantizer index (from 1 on the processor);
//! without `--qp` or `--bitrate`, VBR at a quarter of the bitrate the level of its picture's size
//! and rate allows (3 Mbit/s at 1080p30, level 4.0).
//!
//! **Audio.** With `--audio`, the stream is converted to AAC LC ([`audio`]): folded down to
//! `--channels` (2 by default) with `--levels` where it has more, compressed with `--compress`
//! (`pieria convert`'s options for both), at `--audio-bitrate` kilobits per second (192 up to
//! two channels, 384 above, by default). Each segment holds the audio frames shown before the
//! next segment's first picture. A run from a later segment puts its frames where a run from
//! the first segment does, at the same times: it encodes a run-in of about 11 s before its
//! segment and leaves those frames out (`transcode/audio/start.rs`). `--audio-codec flac` or
//! `alac` encodes it without loss instead, in fMP4 or MP4, and `copy` copies the stream as it is,
//! placed and timed as `pieria remux` does; a later run's frames are then the full run's
//! (`transcode/audio/lossless.rs`, `transcode/audio/copying.rs`).
//!
//! The summary is one line of JSON. Exit status 4 means something here can't be done:
//! another container or codec, no GPU that decodes or encodes it, or audio the codec or the
//! output can't carry.

use std::cell::{Cell, OnceCell};
use std::ffi::OsString;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use pieria_core::{Error, Limits};
use pieria_gpu::decode::Codec;
use pieria_probe::Details;
#[cfg(test)]
use pieria_remux::File;
use pieria_remux::Tracks;
use serde::Serialize;

use crate::gpu_decode::cpu;
use crate::gpu_decode::decoder::Decoder;
use crate::gpu_decode::hosted::{Buffers, depth_of};
use crate::gpu_decode::nvdec::{Api, with_decoder, with_mpeg2};
use crate::gpu_decode::process::Wanted;
use crate::gpu_decode::vaapi;
use crate::gpu_decode::vp9_choice;
use crate::input::open_audio;
#[cfg(test)]
use crate::open;
use crate::{Failure, USAGE, ending, failure, print_json};

mod aspect;
pub(crate) mod audio;
mod cutting;
mod encode;
pub(crate) mod encoders;
pub(crate) mod hls;
mod lending;
mod light;
pub(crate) mod matroska;
pub(crate) mod mp4;
pub(crate) mod options;
mod order;
mod output;
mod placement;
pub(crate) mod reading;
pub(crate) mod setup;
mod shapes;
mod source;
#[cfg(test)]
use source::transcode;
pub(crate) use source::{host, host_options, run};
mod summary;
pub(crate) mod turning;
mod units;
mod vc1;
mod video;

use encode::{Decoded, Encoded, Encoding, Fed, Lent};
use encoders::Choice;
use lending::{Lending, Lends, beside_nvenc, copied, lend, lent_or_copied, nvdec_first, on_nvidia};
use options::{Format, Options};
use output::{Noted, Output};
use placement::Placement;
use reading::{Read, start};
use setup::*;
use summary::summary;

/// Pictures decoded ahead of the encoder.
const PICTURES_AHEAD: usize = 4;

/// The same where the decoder lends them on the GPU: each keeps a surface of its own there, and
/// more were no faster (`docs/decisions/gpu-vaapi.md`).
const LENT_AHEAD: usize = 2;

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
    /// The byte a source cut short ends at.
    #[serde(skip_serializing_if = "Option::is_none")]
    cut_short_at: Option<u64>,
    wall_seconds: f64,
}

/// A file or a host serving reads from the audio and video threads.
type Media<'a> = &'a (dyn pieria_core::Source + Sync);

fn from_source(o: &Options, source: Media<'_>, started: Instant) -> Result<Summary, Failure> {
    let limits = Limits::default();
    let report = pieria_probe::probe(source, &limits).map_err(failure)?;
    let read = Read::open(source, &report.container, &limits)?;
    let file = read.file();
    let (stream, codec) = video_stream(&report, o.video)?;
    // With `--dolby-vision 5`, a profile 5 track's base layer is decoded, as `gpu-decode` does.
    #[cfg(feature = "dolby-vision-5")]
    let base = crate::gpu_decode::dovi::base_layer(stream).filter(|_| o.processing.dolby_vision);
    #[cfg(feature = "dolby-vision-5")]
    let stream = base.as_ref().unwrap_or(stream);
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
    let start = start(source, &file, (stream, codec, &tracks), o)?;
    let mut processing = o.processing.of(codec, details);
    let first = (&tracks, start.map(|s| s.0));
    let bits = source_depth((source, &file), first, (codec, details))?;
    let depth = target_depth(o, bits.unwrap_or(8));
    let upright = turning::Upright::of(details)?;
    let shown = &upright.video;
    let asked = (o.height).map(|h| [even_width(shown.width, shown.height, h), h]);
    processing.scale = asked.or(processing.scale).or(shown_even(shown));
    // Pictures processed anyway keep that depth where the source's changes midway.
    if bits != Some(depth) || processing.any() {
        processing.depth = Some(depth);
    }
    let size = processing.scale.unwrap_or([shown.width, shown.height]);
    let aspect = upright.aspect((&file, stream.id), size);
    options::check_api(o, &processing)?;
    let script = upright.drawn(script(o, start.as_ref().map(|s| s.1))?);
    let input = video::Input {
        source,
        file: &file,
        stream,
        codec,
        tracks,
        start: start.map(|s| s.0),
    };
    let frame_rate = frame_rate(details.frame_rate);
    let plan = plan(o, frame_rate).turned(upright.turn);
    let (shown_as, processing) = (processing, upright.of_coded(&processing));
    let limited = details.colour.as_ref().and_then(|c| c.full_range) == Some(false);
    let of = ([details.width, details.height], bits, limited);
    let unprocessed = Wanted::default();
    let sound = sound((source, &file), &report, o)?;
    let (colour, described) = said(&input, details, &processing);
    let written = AtomicBool::new(false);
    let encoding = |settled| -> Result<Encoding<'_>, Failure> {
        Ok(Encoding {
            wanted: o.encoder,
            frame_rate,
            gop: plan.gop,
            aspect,
            colour,
            last: plan.last,
            cut: plan.cut.as_ref(),
            output: Box::new(Noted {
                output: output(o, (source, &read), stream.id, &plan)?,
                written: &written,
            }),
            audio: None,
            settled,
            expected: (size, depth),
        })
    };
    let run = |(settled, process_on): ((Api, _), _), (lending, kept): Lending<'_>| {
        let kept = kept.filter(|_| lending.get());
        let processed = video::Processing {
            wanted: kept.map_or(&processing, |_| &unprocessed),
            script: script.as_ref(),
            seen: None,
        };
        let to = (settled.0, process_on, &plan, (lending, kept));
        let encoding = (encoding(settled.1)?, described);
        run_threads(o, to, (&input, &processed), encoding, sound.as_ref())
    };
    // Pictures are turned in host memory, so none to be turned is left on a GPU.
    let (decoded, encoded) = nvdec_first(
        &written,
        beside_nvenc(o, (codec, details), &processing, of).filter(|_| plan.turn.is_none()),
        |kept| run(((Api::Nvdec, None), None), (&Cell::new(true), Some(kept))),
        || {
            let shape = (depth, frame_rate, plan.gop);
            let settled = decoding_anywhere(o, &shown_as, (codec, shown), shape)?;
            let kept = on_nvidia(o, (settled.0, codec), &processing, of);
            let process_on = place(o, &processing, (codec, details), (settled, bits))?;
            let run = |lending: &Cell<bool>| run((settled, process_on), (lending, kept));
            match plan.turn {
                Some(_) => copied(&written, run),
                None => lent_or_copied(&written, run),
            }
        },
    )?;
    let mut summary = summary(o, decoded, encoded, started);
    summary.cut_short_at = (plan.cut.as_ref()).and_then(|c| c.tell(source, &file, &limits));
    Ok(summary)
}

/// Where the run writes, as `--format` says: one MP4 or Matroska file (Matroska from Matroska
/// only, copying the source's other tracks), or HLS segments.
fn output<'a>(
    o: &'a Options,
    (source, read): (Media<'a>, &'a Read),
    video: u64,
    plan: &'a Plan,
) -> Result<Box<dyn Output + 'a>, Failure> {
    Ok(match (o.format(), read) {
        (Format::Mp4, _) => Box::new(mp4::Mp4File::create(&o.dir)?),
        (Format::Mkv, Read::Matroska(mkv)) => {
            let file = matroska::MkvFile::create((source, mkv), video, &o.dir)?;
            Box::new(file.turned(plan.turn))
        }
        (Format::Mkv, _) => {
            return Err(unsupported("Matroska output from other than Matroska"));
        }
        (format, _) => {
            let offset_ns = o.offset_ms.saturating_mul(1_000_000);
            let fmp4 = format == Format::Fmp4;
            Box::new(hls::Hls::new(
                &o.dir,
                (plan.from, &plan.starts),
                fmp4,
                offset_ns,
            )?)
        }
    })
}

/// Decodes on the calling thread while a thread of its own encodes and writes, and another
/// converts the audio. The decoder is dropped only after the encoding thread has ended: one
/// GPU driver was seen to hang when a device was destroyed on one thread while another thread
/// that used Vulkan ended. `lending` says whether VA-API's decoder may lend its pictures, and is left
/// saying whether it does; `kept`, that NVDEC's leaves them on the GPU.
fn run_threads(
    o: &Options,
    (api, process_on, plan, (lending, kept)): (Api, Option<cpu::Place>, &Plan, Lending<'_>),
    (input, processing): (&video::Input<'_>, &video::Processing<'_>),
    encoding: (Encoding<'_>, Described),
    sound: Option<&Sound>,
) -> Result<((&'static str, String), Encoded), Failure> {
    let limits = Limits::default();
    let encoding_on = encoding.0.settled;
    let run = |decoder: &mut Decoder<'_>| {
        let auto = matches!(o.encoder.choice, Choice::Auto | Choice::Vaapi);
        let beside = matches!(process_on, Some(cpu::Place::Vaapi(_)));
        let vaapi = auto && (beside || decoder.api() == "vaapi");
        lending.set(lending.get() && (vaapi || kept.is_some()));
        let to = (plan, Lends::by((lending, kept)));
        let result = decode_and_encode(o, to, (input, processing), decoder, (encoding, sound));
        let name = decoder.device_name().unwrap_or_default().to_owned();
        if result.is_ok() {
            ending::done();
        }
        Ok(((decoder.api(), name), result))
    };
    let vulkan = OnceCell::new();
    let ran = if process_on.is_some() || api == Api::Cpu {
        let host = process_on.map(|on| (&vulkan, on));
        cpu::with_decoder_at(input.codec, (None, &limits), host, run)
    } else if (input.codec, api) == (Codec::Mpeg2, Api::Vaapi) {
        let node = setup::node_beside(o, encoding_on).flatten();
        vaapi::with_decoder((input.codec, node), &limits, run)
    } else if (input.codec, api) == (Codec::Mpeg2, Api::Nvdec) {
        with_mpeg2(o.encoder.device, &limits, run)
    } else {
        let (apis, device) = ((o.api, api), o.encoder.device);
        let device = vp9_choice::settled_device(apis, input.codec, device, &limits)?;
        with_decoder((api, input.codec, device), (None, &limits), run)
    };
    let (decoded_by, result) = ran.map_err(|s| s.failure)?;
    Ok((decoded_by, result?))
}

/// Decodes with `decoder` as [`run_threads`] says, its pictures lent as `lends` says, the
/// encoding and audio threads beside it.
fn decode_and_encode(
    o: &Options,
    (plan, lends): (&Plan, Lends),
    (input, processing): (&video::Input<'_>, &video::Processing<'_>),
    decoder: &mut Decoder<'_>,
    ((mut encoding, described), sound): ((Encoding<'_>, Described), Option<&Sound>),
) -> Result<Encoded, Failure> {
    let run = audio::Run {
        whole: plan.cut.is_none(),
        ..audio::Run::of(&plan.starts, plan.from)
    };
    let whole = encoding.settled != Some(Placement::Processor);
    let (pictures, receive) = mpsc::sync_channel::<Fed>(if lends == Lends::No {
        PICTURES_AHEAD
    } else {
        LENT_AHEAD
    });
    let (back, returned) = mpsc::channel::<Vec<u8>>();
    let (tell, decoded_on) = mpsc::channel::<placement::DecodedOn>();
    thread::scope(|scope| {
        let mut audio_thread = None;
        if let (Some(sound), Some(wanted)) = (sound, &o.audio) {
            let file = (input.source, input.file);
            let (queue, thread) = sound.spawn(scope, (&o.file, wanted), file, run)?;
            encoding.audio = Some(queue);
            audio_thread = Some(thread);
        }
        let encoder = thread::Builder::new()
            .spawn_scoped(scope, move || {
                encode::run((encoding, described), (&receive, &decoded_on), &back)
            })
            .map_err(|_| failure(Error::Thread))?;
        if processing.wanted.deinterlace {
            let set = decoder.set_deinterlacing(plan.starts.clone());
            set.map_err(crate::gpu_decode::failure)?;
        }
        let lent = lend(decoder, lends);
        let buffers = Rc::new(Buffers::new(whole));
        decoder.set_buffers(Rc::clone(&buffers));
        let clocked = reading::clocked(input.file);
        let cuts = cuts(plan).within(video::shown(input.file, input.stream.id));
        let mut cutting = cutting::Cutting::new(cuts, clocked);
        let mut turner = turning::Turner::new(plan.turn);
        let mut stopped = false;
        let source = Cell::new(None);
        let seen = |shape| source.set(shape);
        let processing = &video::Processing {
            seen: Some(&seen),
            ..*processing
        };
        let mut out = |frame: &pieria_gpu::decode::Frame<'_>, ns: i64| {
            let lent = lent.take();
            let shared = buffers.take_shared();
            let data = match &shared {
                Some(_) => Vec::new(),
                None => buffers.take(frame, returned.try_recv().unwrap_or_default()),
            };
            let frame = &pieria_gpu::decode::Frame {
                data: &data,
                ..*frame
            };
            let depth = (lent.as_ref()).map_or_else(|| depth_of(frame), Lent::bit_depth);
            cutting.next_from(source.take());
            let Some(segment) = cutting.place(ns, (frame.size, depth))? else {
                return Ok(());
            };
            let picture = Decoded {
                lent,
                depth,
                size: frame.size,
                data,
                chroma: buffers.chroma(),
                shared,
                ns,
                segment,
            };
            let picture = turner.upright(picture, &returned);
            pictures.send(Fed::Picture(picture)).map_err(|_| {
                stopped = true;
                std::io::Error::other("the encoder stopped")
            })
        };
        let mut on_device = |on| {
            // The encoder may have stopped already; its failure is given below.
            let _ = tell.send(on);
        };
        let to = (
            &mut out as &mut video::Out<'_>,
            &mut on_device as &mut video::OnDevice<'_>,
        );
        let decoded = video::decode_to(plan.cut.as_ref(), input, decoder, processing, to);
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
            (Err(d), _) => Err(cutting.refused().unwrap_or(d)),
            (Ok(_), encoded) => encoded,
        }
    })
}

fn unsupported(what: &'static str) -> Failure {
    failure(Error::Unsupported { at: 0, what })
}

#[cfg(test)]
mod gpu_tests;
#[cfg(test)]
mod tests;
