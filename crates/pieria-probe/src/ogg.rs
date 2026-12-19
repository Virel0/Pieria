//! Ogg files (RFC 3533): the logical streams of the first chained link, each described from its
//! first packet, and the duration of every link added up, each from its streams' last granule
//! positions, read from the link's end without reading the rest.

use pieria_core::{Error, Limits, Source};
use pieria_ogg::{OggCodec, OggReader, flac_stream_start, identify, last_granule, link_end};

use crate::audio::{self, Setup};
use crate::mkv::bit_rate;
use crate::report::{Container, Details, Report, Stream};
use crate::{Audio, Codec};

/// A logical stream at the start of a link.
struct Logical {
    serial: u32,
    codec: OggCodec,
    first_packet: Vec<u8>,
}

/// The most bytes of a stream's first packet kept: every codec described here puts what's read
/// in its first few dozen bytes.
const FIRST_PACKET: usize = 1024;

pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let size = source.size().ok_or(Error::Unsupported {
        at: 0,
        what: "an Ogg source of unknown length",
    })?;
    let mut reader = OggReader::new(source, *limits);
    let mut at = 0;
    let mut first_link = None;
    let mut duration_ns: Option<u64> = None;
    let mut links = 0u64;
    loop {
        reader.seek(at);
        let logical = link_start(&mut reader, limits, at)?;
        if logical.is_empty() {
            break;
        }
        links += 1;
        limits.elements(links, at)?;
        let serials: Vec<u32> = logical.iter().map(|l| l.serial).collect();
        let end = link_end(source, &serials, at, size)?;
        let mut longest = None;
        let mut streams = Vec::with_capacity(logical.len());
        for (index, l) in logical.iter().enumerate() {
            let stream = stream(index, l);
            let last = last_granule(source, l.serial, at, end)?.map(|(g, _)| g);
            longest = longest.max(last.and_then(|g| length_ns(&stream, g)));
            streams.push(stream);
        }
        duration_ns = match (duration_ns, longest) {
            (Some(total), Some(more)) => Some(total.saturating_add(more)),
            (total, more) => total.or(more),
        };
        first_link.get_or_insert(streams);
        if end >= size || end <= at {
            break;
        }
        at = end;
    }
    let streams = first_link.ok_or(Error::Invalid {
        at: 0,
        what: "an Ogg file without a stream",
    })?;
    Ok(Report {
        schema: crate::SCHEMA,
        container: Container::Ogg,
        duration_ns,
        start_ns: None,
        bit_rate: bit_rate(Some(size), duration_ns),
        streams,
        chapters: crate::tags::chapters(source, limits, duration_ns)?,
        attachments: Vec::new(),
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// The logical streams whose first pages start the link at `at`: every first page of a link
/// comes before its other pages (RFC 3533, 4).
fn link_start<S: Source + ?Sized>(
    reader: &mut OggReader<'_, S>,
    limits: &Limits,
    at: u64,
) -> Result<Vec<Logical>, Error> {
    let mut logical = Vec::new();
    while let Some(p) = reader.next_packet()? {
        if !p.first {
            break;
        }
        limits.elements(logical.len() as u64 + 1, at)?;
        logical.push(Logical {
            serial: p.serial,
            codec: identify(p.data),
            first_packet: p.data.get(..FIRST_PACKET).unwrap_or(p.data).to_vec(),
        });
    }
    Ok(logical)
}

fn stream(index: usize, l: &Logical) -> Stream {
    let packet = l.first_packet.as_slice();
    let (codec, setup) = match l.codec {
        OggCodec::Vorbis => (Codec::Vorbis, Setup::VorbisIdentification(packet)),
        OggCodec::Opus => (Codec::Opus, Setup::OpusHead(packet)),
        OggCodec::Flac => (
            Codec::Flac,
            flac_stream_start(packet).map_or(Setup::None, Setup::FlacStream),
        ),
        OggCodec::Speex => (Codec::Speex, Setup::None),
        OggCodec::Theora => (Codec::Theora, Setup::None),
        OggCodec::Other => (Codec::Other(signature(packet)), Setup::None),
    };
    let details = match l.codec {
        OggCodec::Vorbis | OggCodec::Opus | OggCodec::Flac | OggCodec::Speex => Details::Audio(
            audio::audio(&codec, setup, &[], audio::Container::default()),
        ),
        OggCodec::Theora | OggCodec::Other => Details::Other,
    };
    Stream {
        index,
        id: u64::from(l.serial),
        codec,
        language: None,
        title: None,
        // Ogg has no such flag; ffprobe gives none either.
        default: false,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        commentary: None,
        details,
    }
}

/// A name for a codec not described, from the letters its first packet starts with, as most of
/// Ogg's codecs start it with their name (a skeleton stream's `fishead`, say).
fn signature(packet: &[u8]) -> String {
    let start = packet
        .iter()
        .position(u8::is_ascii_alphabetic)
        .unwrap_or(0)
        .min(1);
    let name: String = packet
        .iter()
        .skip(start)
        .take(8)
        .take_while(|b| b.is_ascii_alphanumeric())
        .map(|&b| char::from(b))
        .collect();
    if name.is_empty() {
        String::from("unknown")
    } else {
        name
    }
}

/// How long `stream` plays when its last granule position is `granule`: a sample count for the
/// audio codecs described, less Opus's pre-skip (RFC 7845, 4).
fn length_ns(stream: &Stream, granule: u64) -> Option<u64> {
    let Details::Audio(Audio {
        sample_rate: Some(rate),
        encoder_delay,
        ..
    }) = &stream.details
    else {
        return None;
    };
    let samples = granule.saturating_sub(encoder_delay.map_or(0, u64::from));
    let ns = u128::from(samples) * 1_000_000_000 / u128::from(*rate);
    u64::try_from(ns).ok()
}
