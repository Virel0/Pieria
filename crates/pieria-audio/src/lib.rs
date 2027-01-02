//! Decoding one audio stream of any file Pieria reads, with the decoder its codec needs, for
//! jobs on decoded audio such as loudness.
//!
//! [`each_block`] opens a file, picks an audio stream by its place in `pieria_probe`'s report
//! (or the first), and hands its audio to the caller a planar block at a time, as Pieria's
//! decoders give it: integers from FLAC, ALAC, WavPack, Monkey's Audio, TrueHD and PCM,
//! floats from AC-3, E-AC-3, DTS, Opus and float PCM.
//! With each block come the speakers its channels feed. The containers and codecs:
//!
//! - **FLAC** (`pieria-flac`): FLAC files, and FLAC in Matroska and MP4.
//! - **PCM** (`pieria-pcm`): WAV, RF64, BW64, AIFF and AIFF-C files, PCM in Matroska and
//!   QuickTime, and Blu-ray LPCM in transport streams.
//! - **AC-3 and E-AC-3** (`pieria-ac3`): raw streams, and in Matroska, MP4 and transport
//!   streams.
//! - **DTS** (`pieria-dts`): the core with its XCH, XXCH and X96 extensions, and DTS-HD Master
//!   Audio's lossless audio, raw and in DTS-HD files, Matroska, MP4 and transport streams.
//! - **Vorbis** (`pieria-vorbis`): in Ogg, chained links included, and in Matroska.
//! - **Opus** (`pieria-opus`): in Ogg, chained links included, and in Matroska, WebM, MP4 and
//!   transport streams; channel mapping families 0, 1 and 255.
//! - **MP3** (`pieria-mp3`): MP3 files, trimmed as their Xing or Info frame says, and in
//!   Matroska, MP4 and transport streams; MP2 and MP1 (layers II and I) likewise.
//! - **AAC LC and HE-AAC** (`pieria-aac`): raw (ADTS), and in Matroska, MP4 and transport
//!   streams; MP4's priming and padding from an edit list or Apple's `iTunSMPB` note. In LATM
//!   too, as LOAS frames in transport streams (type 0x11) and in Matroska's `A_MS/ACM`.
//! - **ALAC** (`pieria-alac`): in MP4 and Matroska.
//! - **WavPack** (`pieria-wavpack`): WavPack files, and in Matroska; hybrid files with their
//!   correction file where the source has one ([`Source::companion`](pieria_core::Source::companion)),
//!   hybrid Matroska tracks with the correction blocks their blocks carry, and both lossy where
//!   there's no correction.
//! - **Monkey's Audio** (`pieria-ape`): its own files, from version 3.93 on.
//! - **Musepack** (`pieria-mpc`): its own files, of stream versions 7 and 8.
//! - **TrueHD** (`pieria-truehd`): raw, and in Matroska, MP4 and Blu-ray transport streams
//!   (beside the AC-3 stream that shares its packets); its presentation of up to eight
//!   channels, the bed of a stream with Dolby Atmos.
//! - FLAC in Ogg, through `pieria-flac` too.
//! - In MPEG program streams (`.mpg`, `.vob`): AC-3, E-AC-3, DTS, MPEG audio of every layer, AAC
//!   (ADTS) and DVD's LPCM.
//! - In AVI and ASF: PCM, MPEG audio of every layer, AC-3, DTS and AAC (raw or ADTS).
//!
//! Anything else is refused as [`Error::Unsupported`], so a host can hand the file to another
//! tool: other codecs, and DTS with extensions to its core Pieria doesn't decode (LBR beside a
//! core, X96 under lossless audio, and the forms `pieria_dts` names), which ffmpeg decodes to
//! other audio. DTS Express (LBR alone) decodes to its stereo downmix, but a frame `pieria_dts`
//! doesn't take as within its audibility bound of ffmpeg's decoder ends the job as
//! unsupported too.
//! Audio is cut as ffmpeg cuts what it decodes: Matroska's codec delay and an MP4 edit list's
//! start are dropped, and an edit list's end ends the stream; Opus drops its header's pre-skip
//! where the container doesn't say where its audio starts. `docs/decisions/audio-decoding.md`
//! says why, and `docs/observations/audio-decoding.md` and
//! `docs/observations/opus-in-containers.md` what was observed.

#![forbid(unsafe_code)]

mod ahead;
mod alac;
mod asf;
mod avi;
mod frames;
mod latm;
mod matroska;
mod mp4;
mod native;
mod ogg;
mod ps;
mod sink;
mod speakers;
mod stream;
mod ts;
mod window;

use std::ops::ControlFlow;

pub use ahead::{each_block_from_ahead, each_block_threaded, each_block_with_codec};
use pieria_core::{Error, Limits, Source, Threads};
pub use pieria_pcm::Audio;
use pieria_probe::{AudioProfile, Codec, Container, Details, Report};
pub use sink::Timed;
pub use speakers::alac_order;
use window::Seek;
pub use window::{each_block_at_cluster, each_block_from, each_block_placed, each_block_timed};

use crate::native::Native;
use crate::sink::{Harm, Sink};

/// What [`each_block`] decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// The stream's codec.
    pub codec: Codec,
    /// Samples per channel handed out.
    pub samples: u64,
    /// Frames handed out with part of their audio damaged: DTS frames whose XCH, XXCH or X96
    /// data were damaged, the core kept and the rest silent (`docs/decisions/dts-extensions.md`).
    /// Frames that didn't decode at all are stepped over, not counted here.
    pub damaged: u64,
    /// Places where the sound breaks: frames that didn't decode, one or a run of them, after one
    /// that did. Those before the first that did aren't counted, as a decode that starts midway
    /// may need to find its feet. Counted in containers and raw streams of frames; FLAC,
    /// WavPack, Monkey's Audio, Musepack and Ogg files of their own say nothing here.
    pub breaks: u64,
    /// Whether the last of them had no sound after it: the stream ends there, or a part of a file
    /// that was cut out does, in the middle of a frame.
    pub ends_broken: bool,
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
    let seek = Seek::default();
    decode(
        source,
        stream,
        limits,
        Threads::ONE,
        &seek,
        &mut |_| {},
        &mut each,
    )
}

/// [`each_block`], calling `found` with the stream's codec once it is known, before the first
/// block. Decoders that split their own work, as FLAC files, Ogg's Vorbis and FLAC, WavPack
/// and Monkey's Audio files, and ALAC in MP4 and Matroska do, use `threads`.
fn decode<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    threads: Threads,
    seek: &Seek<'_>,
    found: &mut dyn FnMut(&Codec),
    each: &mut sink::Each<'_>,
) -> Result<Decoded, Error> {
    let (chosen, codec) = choose(source, stream, limits)?;
    found(&codec);
    let harm = Harm::default();
    let seek = seek.counting(&harm);
    let samples = chosen.decode(source, &codec, limits, threads, &seek, each)?;
    Ok(harm.decoded(codec, samples))
}

/// The stream a decode reads, once chosen: a file that is one stream, or the stream at `place`
/// in a container's `pieria_probe` report.
enum Chosen {
    Native(Native),
    Contained { report: Report, place: usize },
}

/// Chooses the stream [`decode`] reads, as it describes, and says its codec. Refuses a stream
/// the file doesn't have, one that isn't audio, and a codec Pieria doesn't decode.
fn choose<S: Source + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
) -> Result<(Chosen, Codec), Error> {
    if let Some(native) = Native::sniff(source, limits)? {
        if stream.is_some_and(|s| s != 0) {
            return Err(unsupported("a stream the file doesn't have"));
        }
        let codec = match native {
            Native::Flac => Codec::Flac,
            Native::Pcm => Codec::Pcm,
            Native::Ac3 => Codec::Ac3,
            Native::Dts | Native::Carrier(_) => Codec::Dts,
            Native::Mp3 => Codec::Mp3,
            Native::Mp2 => Codec::Mp2,
            Native::Mp1 => Codec::Mp1,
            Native::Aac => Codec::Aac,
            Native::WavPack => Codec::WavPack,
            Native::Ape => Codec::Ape,
            Native::Musepack => Codec::Musepack,
            Native::TrueHd => Codec::TrueHd,
        };
        return Ok((Chosen::Native(native), codec));
    }
    let report = pieria_probe::probe(source, limits)?;
    let place = match stream {
        Some(index) => index,
        None => report
            .streams
            .iter()
            .position(|s| matches!(s.details, Details::Audio(_)))
            .ok_or(unsupported("a stream the file doesn't have"))?,
    };
    let chosen = report
        .streams
        .get(place)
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
        | Codec::WavPack
        | Codec::Ape
        | Codec::Musepack
        | Codec::TrueHd => true,
        // DTS is left to the frames: the core's extensions, lossless audio and DTS Express
        // (LBR alone) decode where `pieria_dts` decodes them, and a frame with what it doesn't
        // (LBR beside a core, lossless audio it refuses) or that it marks incomplete (an LBR
        // frame not taken as within the audibility bound of ffmpeg's decoder) ends the job as
        // unsupported, in a container or a raw stream alike.
        Codec::Dts => audio.profile.is_none_or(|p| {
            matches!(
                p,
                AudioProfile::Dts
                    | AudioProfile::DtsEs
                    | AudioProfile::Dts96
                    | AudioProfile::DtsHdHra
                    | AudioProfile::DtsHdMa
                    | AudioProfile::DtsExpress
            )
        }),
        // AAC LC, HE-AAC and HE-AACv2 (parametric stereo) all decode; what the decoder
        // refuses, SBR with more than two channels, ends the job.
        Codec::Aac | Codec::AacLatm => audio.profile.is_none_or(|p| {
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
    let codec = chosen.codec.clone();
    Ok((Chosen::Contained { report, place }, codec))
}

impl Chosen {
    /// Whether the file is made of Matroska's clusters.
    fn has_clusters(&self) -> bool {
        matches!(self, Self::Contained { report, .. }
            if matches!(report.container, Container::Matroska | Container::WebM))
    }

    /// Whether the file is a transport or a program stream, whose packets say when they play.
    fn has_packet_times(&self) -> bool {
        matches!(self, Self::Contained { report, .. }
            if matches!(report.container, Container::MpegTs | Container::MpegPs))
    }

    /// Whether the stream's decoder reads and decodes on threads of its own when given more
    /// than one, handing its blocks to the calling thread: ALAC in MP4 and Matroska.
    fn reads_on_own_thread(&self, codec: &Codec) -> bool {
        let Self::Contained { report, .. } = self else {
            return false;
        };
        let container = matches!(
            report.container,
            Container::Matroska | Container::WebM | Container::Mp4 | Container::QuickTime
        );
        container && *codec == Codec::Alac
    }

    /// Decodes the stream, whose codec is `codec`, calling `each` with every block, and says
    /// how many samples per channel it handed out. Where `seek` says, from near a time, telling
    /// where blocks sit.
    fn decode<S: Source + Sync + ?Sized>(
        &self,
        source: &S,
        codec: &Codec,
        limits: &Limits,
        threads: Threads,
        seek: &Seek<'_>,
        mut each: &mut sink::Each<'_>,
    ) -> Result<u64, Error> {
        let (report, place) = match self {
            Self::Native(native) => {
                let (start, trim) = native.start(source)?;
                let mut sink = Sink::new(&mut each, trim);
                seek.tell(&mut sink);
                native.decode(source, start, limits, threads, seek, &mut sink)?;
                return Ok(sink.samples);
            }
            Self::Contained { report, place } => (report, *place),
        };
        let stream = report
            .streams
            .get(place)
            .ok_or(unsupported("a stream the file doesn't have"))?;
        let id = stream.id;
        match report.container {
            Container::Matroska | Container::WebM => {
                matroska::decode(source, id, codec, limits, threads, seek, each)
            }
            Container::Mp4 | Container::QuickTime => {
                mp4::decode(source, id, codec, limits, threads, seek, each)
            }
            Container::MpegTs => ts::decode(source, id, codec, limits, seek, each),
            Container::Ogg => {
                ogg::decode(source, report, stream.index, limits, threads, seek, each)
            }
            Container::MpegPs => ps::decode(source, id, codec, limits, seek, each),
            Container::Avi => avi::decode(source, id, codec, limits, seek, each),
            Container::Asf => asf::decode(source, id, codec, limits, seek, each),
            // Told apart by `Native::sniff` before the report; never reached.
            Container::Flac
            | Container::Wave
            | Container::Aiff
            | Container::WavPack
            | Container::Ape
            | Container::Musepack
            | Container::Mp3
            | Container::Adts
            | Container::Ac3
            | Container::Eac3
            | Container::Dts
            | Container::TrueHd => Err(unsupported("a file of one stream, not a container")),
        }
    }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}
