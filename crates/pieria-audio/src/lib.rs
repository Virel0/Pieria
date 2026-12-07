//! Decoding one audio stream of any file Pieria reads, with the decoder its codec needs, for
//! jobs on decoded audio such as loudness.
//!
//! [`each_block`] opens a file, picks an audio stream by its place in `pieria_probe`'s report
//! (or the first), and hands its audio to the caller a planar block at a time, as Pieria's
//! decoders give it: integers from FLAC, ALAC, WavPack and PCM, floats from AC-3, E-AC-3, DTS,
//! Opus and float PCM.
//! With each block come the speakers its channels feed. The containers and codecs:
//!
//! - **FLAC** (`pieria-flac`): FLAC files, and FLAC in Matroska and MP4.
//! - **PCM** (`pieria-pcm`): WAV, RF64, BW64, AIFF and AIFF-C files, PCM in Matroska and
//!   QuickTime, and Blu-ray LPCM in transport streams.
//! - **AC-3 and E-AC-3** (`pieria-ac3`): raw streams, and in Matroska, MP4 and transport
//!   streams.
//! - **DTS** (`pieria-dts`): the core alone, raw and in Matroska, MP4 and transport streams.
//! - **Vorbis** (`pieria-vorbis`): in Ogg, chained links included, and in Matroska.
//! - **Opus** (`pieria-opus`): in Ogg, chained links included, and in Matroska, WebM, MP4 and
//!   transport streams; channel mapping families 0, 1 and 255.
//! - **MP3** (`pieria-mp3`): MP3 files, trimmed as their Xing or Info frame says, and in
//!   Matroska, MP4 and transport streams; MP2 and MP1 (layers II and I) likewise.
//! - **AAC LC and HE-AAC** (`pieria-aac`): raw (ADTS), and in Matroska, MP4 and transport
//!   streams; MP4's priming and padding from an edit list or Apple's `iTunSMPB` note.
//! - **ALAC** (`pieria-alac`): in MP4 and Matroska.
//! - **WavPack** (`pieria-wavpack`): WavPack files, and in Matroska; not its hybrid mode.
//! - FLAC in Ogg, through `pieria-flac` too.
//!
//! Anything else is refused as [`Error::Unsupported`], so a host can hand the file to another
//! tool: other codecs, HE-AACv2, DTS with extensions to its core, which ffmpeg decodes to other audio,
//! and Blu-ray LPCM 7.1, whose channel order wasn't observed. Audio is cut as ffmpeg cuts what
//! it decodes: Matroska's codec delay and an MP4 edit list's start are dropped, and an edit
//! list's end ends the stream; Opus drops its header's pre-skip where the container doesn't say
//! where its audio starts. `docs/decisions/audio-decoding.md` says why, and
//! `docs/observations/audio-decoding.md` and `docs/observations/opus-in-containers.md` what was
//! observed.

#![forbid(unsafe_code)]

mod ahead;
mod frames;
mod matroska;
mod mp4;
mod native;
mod ogg;
mod sink;
mod speakers;
mod ts;

use std::ops::ControlFlow;

pub use ahead::{each_block_threaded, each_block_with_codec};
use pieria_core::{Error, Limits, Source, Threads};
pub use pieria_pcm::Audio;
use pieria_probe::{AudioProfile, Codec, Container, Details};
pub use speakers::alac_order;

use crate::native::Native;
use crate::sink::Sink;

/// What [`each_block`] decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// The stream's codec.
    pub codec: Codec,
    /// Samples per channel handed out.
    pub samples: u64,
}

/// Decodes audio stream `stream` of the file in `source` (its place in `pieria_probe`'s report;
/// 0 for a file that is one stream), or its first audio stream, calling `each` with every block
/// in order, until the stream ends or `each` says to stop, within `limits`. With each block
/// come the speakers of its channels, one `pieria_probe::speakers` bit each, or 0 where the
/// stream doesn't say. A frame that doesn't decode is stepped over, as ffmpeg steps over it;
/// a stream in which none decodes is an error.
pub fn each_block<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    mut each: impl FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    decode(source, stream, limits, Threads::ONE, &mut |_| {}, &mut each)
}

/// [`each_block`], calling `found` with the stream's codec once it is known, before the first
/// block. Decoders that split their own work, as Ogg's Vorbis and FLAC and WavPack files do,
/// use `threads`.
fn decode<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    threads: Threads,
    found: &mut dyn FnMut(&Codec),
    mut each: &mut sink::Each<'_>,
) -> Result<Decoded, Error> {
    if let Some(native) = Native::sniff(source)? {
        if stream.is_some_and(|s| s != 0) {
            return Err(unsupported("a stream the file doesn't have"));
        }
        let codec = match native {
            Native::Flac => Codec::Flac,
            Native::Pcm => Codec::Pcm,
            Native::Ac3 => Codec::Ac3,
            Native::Dts => Codec::Dts,
            Native::Mp3 => Codec::Mp3,
            Native::Mp2 => Codec::Mp2,
            Native::Mp1 => Codec::Mp1,
            Native::Aac => Codec::Aac,
            Native::WavPack => Codec::WavPack,
        };
        found(&codec);
        let (start, trim) = native.start(source)?;
        let mut sink = Sink::new(&mut each, trim);
        native.decode(source, start, limits, threads, &mut sink)?;
        return Ok(Decoded {
            codec,
            samples: sink.samples,
        });
    }
    let report = pieria_probe::probe(source, limits)?;
    let chosen = match stream {
        Some(index) => report.streams.get(index),
        None => report
            .streams
            .iter()
            .find(|s| matches!(s.details, Details::Audio(_))),
    }
    .ok_or(unsupported("a stream the file doesn't have"))?;
    let Details::Audio(audio) = &chosen.details else {
        return Err(unsupported("a stream that isn't audio"));
    };
    let decodes = match &chosen.codec {
        Codec::Flac
        | Codec::Pcm
        | Codec::Ac3
        | Codec::Eac3
        | Codec::Vorbis
        | Codec::Opus
        | Codec::Mp3
        | Codec::Mp2
        | Codec::Mp1
        | Codec::Alac
        | Codec::WavPack => true,
        // MP4's MPEG-1 audio object, which can be any layer: the MP3 decoder refuses the
        // others as unsupported.
        Codec::Other(name) => name.as_str() == mp4::MPEG1_AUDIO,
        Codec::Dts => audio.profile.is_none_or(|p| p == AudioProfile::Dts),
        // HE-AACv2's parametric stereo isn't decoded: the decoder refuses a config that
        // signals it and SBR data that carries it, which ends the job. A probe calling a
        // stream HE-AACv2 may only have named it as ffprobe does, without seeing its data.
        Codec::Aac => audio.profile.is_none_or(|p| {
            matches!(
                p,
                AudioProfile::AacLc | AudioProfile::HeAac | AudioProfile::HeAacV2
            )
        }),
        _ => false,
    };
    if !decodes {
        return Err(unsupported("a codec Pieria doesn't decode"));
    }
    let (id, codec) = (chosen.id, &chosen.codec);
    found(codec);
    let samples = match report.container {
        Container::Matroska | Container::WebM => matroska::decode(source, id, codec, limits, each),
        Container::Mp4 | Container::QuickTime => mp4::decode(source, id, codec, limits, each),
        Container::MpegTs => ts::decode(source, id, codec, limits, each),
        Container::Ogg => ogg::decode(source, &report, chosen.index, limits, threads, each),
    }?;
    Ok(Decoded {
        codec: chosen.codec.clone(),
        samples,
    })
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}
