//! Files that are one audio stream with no container around it: FLAC, WAV and AIFF, WavPack,
//! Monkey's Audio, Musepack and MPEG audio files, and raw AAC (ADTS), AC-3, E-AC-3, DTS and TrueHD
//! streams. Each is told by its first bytes, past an ID3v2 tag where one comes first, and
//! described from its own headers: FLAC's STREAMINFO, the WAV or AIFF header, the first WavPack
//! block, Monkey's Audio's and Musepack's headers, the first frames of the others.
//! `docs/decisions/probe-raw-audio.md` says how long each lasts.

mod dtshd;
pub use dtshd::{DtsHdStream, dts_hd_stream};
mod frames;

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::audio::{self, Setup};
use crate::mkv::bit_rate;
use crate::report::{Audio, Container, Details, Report, Stream};
use crate::{Codec, bit_rates, speakers};

/// What a file without a container is, by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawFile {
    /// A FLAC file, perhaps after an ID3v2 tag.
    Flac,
    /// WAV, RF64, BW64, AIFF or AIFF-C.
    Pcm,
    /// An AC-3 or E-AC-3 sync frame.
    Ac3,
    /// A DTS core frame (big-endian, 16-bit words), or a DTS-HD substream.
    Dts,
    /// An MP3 frame, perhaps after an ID3v2 tag.
    Mp3,
    /// An MPEG audio Layer II frame (MP2), likewise.
    Mp2,
    /// An MPEG audio Layer I frame (MP1), likewise.
    Mp1,
    /// An ADTS frame: AAC with a header on each frame.
    Adts,
    /// A WavPack block.
    WavPack,
    /// A Monkey's Audio file, perhaps after an ID3v2 tag.
    Ape,
    /// A Musepack file, likewise.
    Musepack,
    /// A TrueHD access unit with a major sync, as Dolby's TrueHD files start (Dolby's bitstream
    /// description, section 5.3).
    TrueHd,
}

impl RawFile {
    /// The kind of file in `source`, by its first bytes; for a file that starts with an ID3v2
    /// tag, as MP3 files and some FLAC files do, by the bytes after the tag.
    pub fn sniff<S: Source + ?Sized>(source: &S) -> Result<Option<Self>, Error> {
        let mut head = [0u8; 10];
        let got = read_up_to(source, 0, &mut head)?;
        let head = head.get(..got).unwrap_or_default();
        let Some(after) = id3_end(head) else {
            return Ok(Self::of(head));
        };
        let mut marker = [0u8; 6];
        let got = read_up_to(source, after, &mut marker)?;
        let marker = marker.get(..got).unwrap_or_default();
        Ok(match Self::of(marker) {
            file @ Some(Self::Flac | Self::Ape | Self::Musepack) => file,
            None if marker.first() == Some(&0) => past_zeros(source, after)?,
            _ => Self::mpeg(marker),
        })
    }

    /// The kind of file `head`, its first bytes, starts.
    pub fn of(head: &[u8]) -> Option<Self> {
        match head {
            [b'f', b'L', b'a', b'C', ..] => Some(Self::Flac),
            // An AVI file, which is RIFF too.
            [b'R', b'I', b'F', b'F', _, _, _, _, b'A', b'V', ..] => None,
            [b'R', b'I', b'F', b'F', ..]
            | [b'R', b'F', b'6', b'4', ..]
            | [b'B', b'W', b'6', b'4', ..]
            | [b'F', b'O', b'R', b'M', ..] => Some(Self::Pcm),
            [0x0B, 0x77, ..] => Some(Self::Ac3),
            [_, _, _, _, 0xF8, 0x72, 0x6F, 0xBA, ..] => Some(Self::TrueHd),
            [b'w', b'v', b'p', b'k', ..] => Some(Self::WavPack),
            // Then the version times a thousand, which no text has: 3584 to 4095.
            [b'M', b'A', b'C', b' ' | b'F', _, 0x0E | 0x0F, ..] => Some(Self::Ape),
            // The first packet after the marker, or the stream's version in the lower four bits.
            [b'M', b'P', b'C', b'K', b'A'..=b'Z', b'A'..=b'Z', ..] => Some(Self::Musepack),
            [b'M', b'P', b'+', version, ..] if version & 15 == 7 => Some(Self::Musepack),
            [0x7F, 0xFE, 0x80, 0x01, ..] | [0x64, 0x58, 0x20, 0x25, ..] => Some(Self::Dts),
            // ADTS's sync word and its two bits after the ID clear; MPEG audio sets them
            // (`docs/observations/aac-setup-data.md`).
            [0xFF, b, ..] if b & 0xF6 == 0xF0 => Some(Self::Adts),
            _ => Self::mpeg(head),
        }
    }

    /// MPEG audio of the layer the frame header `head` starts with gives.
    fn mpeg(head: &[u8]) -> Option<Self> {
        match pieria_mp3::Header::parse(head).ok()?.layer {
            1 => Some(Self::Mp1),
            2 => Some(Self::Mp2),
            _ => Some(Self::Mp3),
        }
    }
}

/// Where the ID3v2 tag that `head`, a file's first 10 bytes, starts ends: its size, 28 bits in
/// four bytes of seven, after its 10-byte header, and a 10-byte footer where its flags say
/// (ID3v2.4, section 3.1). `None` where the file doesn't start with a tag.
pub fn id3_end(head: &[u8]) -> Option<u64> {
    let &[b'I', b'D', b'3', _, _, flags, a, b, c, d] = head.get(..10)? else {
        return None;
    };
    let size = [a, b, c, d]
        .iter()
        .fold(0u64, |n, &x| (n << 7) | u64::from(x & 0x7F));
    let footer = if flags & 0x10 != 0 { 10 } else { 0 };
    Some(10 + size + footer)
}

/// The Monkey's Audio file after the zeros at byte `at`, which some of its taggers leave after an
/// ID3v2 tag without counting them in its size.
fn past_zeros<S: Source + ?Sized>(source: &S, at: u64) -> Result<Option<RawFile>, Error> {
    let mut window = vec![0u8; 64 * 1024];
    let got = read_up_to(source, at, &mut window)?;
    let window = window.get(..got).unwrap_or_default();
    let from = window.iter().position(|&b| b != 0).unwrap_or(got);
    let file = RawFile::of(window.get(from..).unwrap_or_default());
    Ok(file.filter(|&file| file == RawFile::Ape))
}

/// The kind of file in `source`, as [`RawFile::sniff`] tells it, where the probe takes it as
/// that: a stream of frames must have a second frame where its first ends, unless the file
/// ends there, so that bytes of another kind that happen to start like a frame aren't taken
/// for one. Each codec's frame header gives the frame's length.
pub(crate) fn kind<S: Source + ?Sized>(source: &S) -> Result<Option<RawFile>, Error> {
    let Some(raw) = RawFile::sniff(source)? else {
        return Ok(None);
    };
    let frames = matches!(
        raw,
        RawFile::Ac3 | RawFile::Dts | RawFile::Mp3 | RawFile::Mp2 | RawFile::Mp1 | RawFile::Adts
    );
    if !frames {
        return Ok(Some(raw));
    }
    let mut head = [0u8; 10];
    let got = read_up_to(source, 0, &mut head)?;
    let at = id3_end(head.get(..got).unwrap_or_default()).unwrap_or(0);
    let mut start = vec![0u8; frames::START];
    let got = read_up_to(source, at, &mut start)?;
    let start = start.get(..got).unwrap_or_default();
    let length = |data: &[u8]| -> Option<usize> {
        match raw {
            RawFile::Ac3 => pieria_headers::ac3::parse_syncframe(data)
                .ok()
                .map(|f| f.size()),
            RawFile::Dts => pieria_headers::dts::describe(data).ok().map(|f| f.size()),
            RawFile::Adts => pieria_headers::aac::parse_adts(data)
                .ok()
                .map(|h| h.frame_length),
            _ => pieria_mp3::Header::parse(data)
                .ok()
                .map(|h| h.frame_length()),
        }
    };
    let second = length(start)
        .filter(|&n| n > 0)
        .is_some_and(|n| match start.get(n..) {
            Some(rest) if !rest.is_empty() => length(rest).is_some(),
            // The file ends with the first frame.
            _ => source.size() == Some(at.saturating_add(n as u64)),
        });
    Ok(second.then_some(raw))
}

/// What [`probe`] found: the file's kind, its stream, and its time.
struct Described {
    container: Container,
    codec: Codec,
    audio: Audio,
    duration_ns: Option<u64>,
    start_ns: Option<i64>,
}

/// Describes the file in `source`, which [`RawFile::sniff`] found to be `kind`.
pub(crate) fn probe<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    kind: RawFile,
) -> Result<Report, Error> {
    let d = match kind {
        RawFile::Flac => flac(source)?,
        RawFile::Pcm => pcm(source, limits)?,
        RawFile::WavPack => wavpack(source, limits)?,
        RawFile::Ape => ape(source, limits)?,
        RawFile::Musepack => musepack(source, limits)?,
        RawFile::Mp3 | RawFile::Mp2 | RawFile::Mp1 => frames::mpeg(source)?,
        RawFile::Adts => frames::adts(source)?,
        RawFile::Ac3 => frames::dolby(source)?,
        RawFile::Dts => frames::dts(source)?,
        RawFile::TrueHd => frames::truehd(source)?,
    };
    report(source, limits, kind, d, None)
}

/// Read the DTS-HD presentation clock without treating the wrapper as a core frame.
pub(crate) fn dtshd<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let (d, header) = dtshd::read(source, limits)?;
    report(source, limits, RawFile::Dts, d, Some(header))
}

fn report<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    kind: RawFile,
    d: Described,
    dts_hd_header: Option<crate::DtsHdHeader>,
) -> Result<Report, Error> {
    let audio = Details::Audio(d.audio);
    let stream_bit_rate = match kind {
        RawFile::Ac3 | RawFile::Dts if dts_hd_header.is_none() => {
            bit_rates::from_headers(&d.codec, Some(&frames::read_start(source)?), &audio)
        }
        RawFile::Pcm => bit_rates::from_headers(&d.codec, None, &audio),
        _ => None,
    };
    Ok(Report {
        schema: crate::SCHEMA,
        dts_hd_header,
        container: d.container,
        duration_ns: d.duration_ns,
        start_ns: d.start_ns,
        bit_rate: bit_rate(source.size(), d.duration_ns),
        streams: vec![Stream {
            index: 0,
            id: 0,
            codec: d.codec,
            language: None,
            title: None,
            default: false,
            forced: false,
            hearing_impaired: None,
            visual_impaired: None,
            commentary: None,
            duration_ns: d.duration_ns,
            bit_rate: stream_bit_rate,
            details: audio,
        }],
        // FLAC and MPEG audio files keep their chapters in their tags, and with Monkey's Audio
        // and Musepack files their pictures, which come after the one stream.
        chapters: match kind {
            RawFile::Flac | RawFile::Mp3 | RawFile::Mp2 | RawFile::Mp1 => {
                crate::tags::chapters(source, limits, d.duration_ns)?
            }
            _ => Vec::new(),
        },
        attachments: match kind {
            RawFile::Flac
            | RawFile::Mp3
            | RawFile::Mp2
            | RawFile::Mp1
            | RawFile::Ape
            | RawFile::Musepack => crate::tags::pictures::attachments(source, limits, 1)?,
            _ => Vec::new(),
        },
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// A FLAC file: STREAMINFO, the first metadata block, gives the details and the length.
fn flac<S: Source + ?Sized>(source: &S) -> Result<Described, Error> {
    let mut head = [0u8; 10];
    let got = read_up_to(source, 0, &mut head)?;
    let at = id3_end(head.get(..got).unwrap_or_default()).unwrap_or(0);
    // The marker, a metadata block header and STREAMINFO's 34 bytes (RFC 9639, 8.1, 8.2).
    let mut start = [0u8; 42];
    read_exact_at(source, at, &mut start)?;
    let info = pieria_headers::flac::parse_header(&start)?;
    let details = audio::audio(
        &Codec::Flac,
        Setup::FlacStream(&start),
        &[],
        audio::Container::default(),
    );
    Ok(Described {
        container: Container::Flac,
        codec: Codec::Flac,
        audio: details,
        duration_ns: info
            .total_samples
            .and_then(|n| duration_ns(n, info.sample_rate)),
        start_ns: Some(0),
    })
}

/// A WAV, RF64, BW64, AIFF or AIFF-C file, as `pieria_pcm` reads its header.
fn pcm<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Described, Error> {
    let file = pieria_pcm::read(source, limits)?;
    let container = match file.container {
        pieria_pcm::Container::Aiff | pieria_pcm::Container::AiffC => Container::Aiff,
        _ => Container::Wave,
    };
    let details = Audio {
        sample_rate: Some(file.sample_rate),
        channels: Some(u32::from(file.channels)),
        speakers: file.speakers,
        bit_depth: Some(file.valid_bits),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    };
    Ok(Described {
        container,
        codec: Codec::Pcm,
        audio: details,
        duration_ns: duration_ns(file.frames, file.sample_rate),
        start_ns: Some(0),
    })
}

/// A WavPack file: its first block's header gives the depth and the length, its flags or a
/// sub-block the rate, and a channel info sub-block, where there is one, the channels and their
/// speakers; without one a block holds one channel or two. The block isn't decoded, so hybrid
/// files are described too.
fn wavpack<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Described, Error> {
    use pieria_wavpack::{HEADER, Header};
    let mut head = [0u8; HEADER];
    read_exact_at(source, 0, &mut head)?;
    let header = Header::parse(&head)?;
    let size = limits.allocation((header.size - HEADER) as u64, 0)?;
    let mut body = vec![0u8; size];
    read_exact_at(source, HEADER as u64, &mut body)?;
    let layout = pieria_wavpack::layout(&body)?;
    let (channels, mask) = layout.channels.unwrap_or((header.channels(), 0));
    let sample_rate = header.sample_rate().or(layout.sample_rate);
    let speakers = masked(mask, channels);
    let bit_depth = if header.float() {
        32
    } else {
        header.bytes_per_sample() * 8
    };
    let details = Audio {
        sample_rate,
        channels: Some(u32::from(channels)),
        speakers,
        bit_depth: Some(bit_depth),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    };
    let duration_ns = header
        .total_samples
        .zip(sample_rate)
        .and_then(|(n, rate)| duration_ns(n, rate));
    Ok(Described {
        container: Container::WavPack,
        codec: Codec::WavPack,
        audio: details,
        duration_ns,
        start_ns: Some(0),
    })
}

/// The speakers of `channels` channels with the WAV channel mask `mask`; mono's centre and
/// stereo's pair without one.
fn masked(mask: u32, channels: u8) -> Option<u32> {
    match (mask, channels) {
        (0, 1) => Some(speakers::C),
        (0, 2) => Some(speakers::L | speakers::R),
        (0, _) => None,
        (mask, n) => pieria_pcm::wave_order(mask, n).map(|o| o.iter().fold(0, |m, s| m | s)),
    }
}

/// A Monkey's Audio file, by its header, and the header it keeps of the WAV file it was made
/// from for the speakers.
fn ape<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Described, Error> {
    let info = pieria_ape::read(source, limits)?.info;
    let details = Audio {
        sample_rate: Some(info.sample_rate),
        channels: Some(u32::from(info.channels)),
        speakers: masked(info.mask, info.channels),
        bit_depth: Some(info.bits_per_sample),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    };
    Ok(Described {
        container: Container::Ape,
        codec: Codec::Ape,
        audio: details,
        duration_ns: duration_ns(info.samples(), info.sample_rate),
        start_ns: Some(0),
    })
}

/// A Musepack file, by its header.
fn musepack<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Described, Error> {
    let info = pieria_mpc::read(source, limits)?.info;
    let details = Audio {
        sample_rate: Some(info.sample_rate),
        channels: Some(u32::from(info.channels)),
        speakers: masked(0, info.channels),
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    };
    Ok(Described {
        container: Container::Musepack,
        codec: Codec::Musepack,
        audio: details,
        duration_ns: info.samples.and_then(|n| duration_ns(n, info.sample_rate)),
        start_ns: Some(0),
    })
}

/// `samples` samples at `rate` per second, in nanoseconds.
fn duration_ns(samples: u64, rate: u32) -> Option<u64> {
    if rate == 0 {
        return None;
    }
    let ns = u128::from(samples) * 1_000_000_000 / u128::from(rate);
    u64::try_from(ns).ok()
}

#[cfg(test)]
thread_local! {
    /// The bytes [`read_up_to`] has copied on this thread, for tests that bound the work.
    static COPIED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Reads up to `buf.len()` bytes at `at`, as many as the source holds there.
fn read_up_to<S: Source + ?Sized>(source: &S, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
    #[cfg(test)]
    COPIED.with(|c| c.set(c.get() + buf.len() as u64));
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        let offset = at.saturating_add(got as u64);
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(got)
}

#[cfg(test)]
mod tests;
