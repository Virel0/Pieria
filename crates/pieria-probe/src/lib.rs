//! Describing a media file in Pieria's own versioned types ([`Report`]): its container, duration,
//! chapters, attachments and tags, and each stream's codec and details, read from the container
//! and the codecs' own headers.
//!
//! [`probe`] reads Matroska, WebM, MP4, QuickTime, MPEG transport and program stream, Ogg, AVI
//! and ASF files, and files that are one audio stream without a container ([`RawFile`]): FLAC, WAV, AIFF,
//! WavPack and MPEG audio files, DTS-HD files and raw ADTS, AC-3, E-AC-3, DTS and TrueHD streams.
//! [`keyframes`] lists a video stream's keyframes in the containers.

#![forbid(unsafe_code)]

mod asf;
mod audio;
mod avi;
mod bit_rates;
mod codec;
mod hdr10_plus;
mod keyframes;
mod mkv;
mod mp4;
mod ogg;
mod packets;
mod ps;
mod rates;
mod raw;
mod report;
pub mod speakers;
pub mod tags;
mod ts;
mod video;

use pieria_core::{Error, Limits, Source, read_exact_at};

pub use codec::Codec;
pub use keyframes::{Keyframe, KeyframeList, avc_idrs, avc_mp4_track, keyframes, on_movie};
pub use mkv::track_colour;
pub use mp4::entry_colour;
pub use packets::{End, Interval, Packet, PacketList, packets};
pub use raw::{DtsHdStream, RawFile, dts_hd_stream, id3_end};
pub use report::{
    Attachment, Audio, AudioProfile, Chapter, Chroma, Colour, Container, Details, DolbyVision,
    DtsHdHeader, Hdr, Report, SCHEMA, Stream, Subtitle, Video,
};

/// Describes the media file in `source`, within `limits`.
pub fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let mut report = describe(source, limits)?;
    if !matches!(report.container, Container::Matroska | Container::WebM) {
        report.tags = tags::in_lower_case(tags::read(source, limits)?);
    }
    Ok(report)
}

/// The report for `source` from its container's reader, which gives Matroska's tags; the
/// others' are read apart.
fn describe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let mut magic = [0; 4];
    read_exact_at(source, 0, &mut magic)?;
    match magic {
        [0x1A, 0x45, 0xDF, 0xA3] => mkv::probe(source, limits),
        [b'O', b'g', b'g', b'S'] => ogg::probe(source, limits),
        [b'D', b'T', b'S', b'H'] => raw::dtshd(source, limits),
        [b'R', b'I', b'F', b'F'] if is_avi(source) => avi::probe(source, limits),
        [0x30, 0x26, 0xB2, 0x75] if is_asf(source) => asf::probe(source, limits),
        _ if is_mp4(source) => mp4::probe(source, limits),
        [0x47, ..] => ts::probe(source, limits),
        // A Blu-ray stream's first packet can have come at a time that reads as a pack's start,
        // and a pack's clock can read as a sync byte: the next packets' tell.
        start if pieria_ts::ps::starts(start) && !has_m2ts_packets(source) => {
            ps::probe(source, limits)
        }
        // A raw stream's fifth byte can match Blu-ray's one-byte test: such a stream is read
        // as one where the transport stream reader refuses the file.
        _ if is_m2ts(source) => {
            ts::probe(source, limits).or_else(|refused| match raw::kind(source)? {
                Some(kind) => raw::probe(source, limits, kind),
                None => Err(refused),
            })
        }
        _ => match raw::kind(source)? {
            Some(kind) => raw::probe(source, limits, kind),
            None => Err(Error::Unsupported {
                at: 0,
                what: "a container Pieria doesn't describe yet",
            }),
        },
    }
}

/// Whether the file starts with an atom MP4 and QuickTime files start with: a file type, movie,
/// media data, free space or preview atom.
fn is_mp4<S: Source + ?Sized>(source: &S) -> bool {
    let mut kind = [0; 4];
    read_exact_at(source, 4, &mut kind).is_ok()
        && matches!(
            &kind,
            b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"pnot"
        )
}

/// Whether the RIFF file's type is AVI's.
fn is_avi<S: Source + ?Sized>(source: &S) -> bool {
    let mut kind = [0; 4];
    read_exact_at(source, 8, &mut kind).is_ok() && &kind == b"AVI "
}

/// Whether the file starts with the whole identifier of an ASF file's header.
fn is_asf<S: Source + ?Sized>(source: &S) -> bool {
    let mut id = [0; 16];
    read_exact_at(source, 0, &mut id).is_ok() && pieria_asf::is_asf(&id)
}

/// Whether the file starts with three of a Blu-ray transport stream's packets.
fn has_m2ts_packets<S: Source + ?Sized>(source: &S) -> bool {
    [4, 196, 388].into_iter().all(|at| {
        let mut sync = [0; 1];
        read_exact_at(source, at, &mut sync).is_ok() && sync == [0x47]
    })
}

/// Whether the file starts like a Blu-ray transport stream: a 4-byte prefix, then a packet's
/// sync byte.
fn is_m2ts<S: Source + ?Sized>(source: &S) -> bool {
    let mut sync = [0; 1];
    read_exact_at(source, 4, &mut sync).is_ok() && sync == [0x47]
}
