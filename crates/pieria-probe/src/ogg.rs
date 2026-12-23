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
        // The first link's streams are the report's: their comments name them.
        let comments = match first_link {
            None => stream_comments(&mut reader, at, &logical)?,
            Some(_) => Vec::new(),
        };
        for (index, l) in logical.iter().enumerate() {
            let mut stream = stream(index, l);
            if let Some(Some(c)) = comments.get(index) {
                name(&mut stream, c);
            }
            let last = last_granule(source, l.serial, at, end)?.map(|(g, _)| g);
            stream.duration_ns = last.and_then(|g| length_ns(&stream, g));
            longest = longest.max(stream.duration_ns);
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
        dts_hd_header: None,
        schema: crate::SCHEMA,
        container: Container::Ogg,
        duration_ns,
        start_ns: start_ns(source, limits)?,
        bit_rate: bit_rate(Some(size), duration_ns),
        streams,
        chapters: crate::tags::chapters(source, limits, duration_ns)?,
        attachments: Vec::new(),
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// A stream's comments, as (name, value) pairs.
type Comments = Vec<(String, String)>;

/// How many packets after a link's first are looked at for its streams' comment headers, which
/// come first, a stream at a time: enough for FLAC's metadata blocks before its comments.
const HEADER_PACKETS: usize = 64;

/// The comments of each of `logical`'s streams, from the link at `at`: the comment header each
/// stream's packets start with, if one comes within the first packets.
fn stream_comments<S: Source + ?Sized>(
    reader: &mut OggReader<'_, S>,
    at: u64,
    logical: &[Logical],
) -> Result<Vec<Option<Comments>>, Error> {
    let mut found: Vec<Option<Comments>> = vec![None; logical.len()];
    reader.seek(at);
    for _ in 0..HEADER_PACKETS.saturating_add(logical.len()) {
        if found.iter().all(Option::is_some) {
            break;
        }
        let Some(p) = reader.next_packet()? else {
            break;
        };
        let Some(i) = logical.iter().position(|l| l.serial == p.serial) else {
            continue;
        };
        if p.first || found.get(i).is_some_and(Option::is_some) {
            continue;
        }
        let flac = logical.get(i).is_some_and(|l| l.codec == OggCodec::Flac);
        if let Some(slot) = found.get_mut(i) {
            *slot = crate::tags::stream_comments(p.data, flac);
        }
    }
    Ok(found)
}

/// A stream's language and title from its `LANGUAGE` and `TITLE` comments, which ffprobe gives
/// as the stream's tags; `und` and an empty language count as none.
fn name(stream: &mut Stream, comments: &[(String, String)]) {
    let find = |name: &str| {
        comments
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    stream.language = find("language").filter(|l| !l.is_empty() && l != "und");
    stream.title = find("title").filter(|t| !t.is_empty());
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
        // From its last granule position, once that's found.
        duration_ns: None,
        // Vorbis's nominal rate, from its identification header, as ffprobe gives it.
        bit_rate: match l.codec {
            OggCodec::Vorbis => pieria_headers::vorbis::parse_identification(packet)
                .ok()
                .and_then(|i| i.bitrate_nominal)
                .map(u64::from)
                .filter(|b| *b > 0),
            _ => None,
        },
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

/// How many of a file's first packets are looked at for its start: past every stream's headers
/// to the first page of each one's audio.
const START_PACKETS: usize = 256;

/// When the file starts, as ffprobe's `start_time` gives it (`docs/observations/ogg-probe.md`):
/// for an Opus stream, its first audio page's granule position less the samples of the
/// packets that end on that page, as their TOC bytes count them (RFC 6716, 3.1), at 48 kHz,
/// the pre-skip kept in, or 0 where that page is the stream's last; for FLAC, 0, as ffprobe
/// gives it however its granule positions start. The earliest of the first link's streams, so
/// unknown where any of them is Vorbis or another codec, as a Vorbis packet's length takes its
/// setup header's modes, and where an Opus stream's start isn't found among the first packets
/// or doesn't fit in nanoseconds.
fn start_ns<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Option<i64>, Error> {
    let mut reader = OggReader::new(source, *limits);
    // Each stream: its codec, the samples of its audio packets so far, and its start once its
    // first audio page is read, `None` in it where that doesn't fit.
    let mut streams: Vec<(u32, OggCodec, i64, Option<Option<i64>>)> = Vec::new();
    let mut past_first_pages = false;
    for _ in 0..START_PACKETS {
        let Some(p) = reader.next_packet()? else {
            break;
        };
        if p.first {
            // A link's streams all begin before any of them goes on; a later one is the next
            // link's.
            if past_first_pages {
                break;
            }
            limits.elements(u64::try_from(streams.len()).unwrap_or(u64::MAX) + 1, 0)?;
            streams.push((p.serial, identify(p.data), 0, None));
            continue;
        }
        past_first_pages = true;
        let Some((_, codec, samples, start)) = streams.iter_mut().find(|s| s.0 == p.serial) else {
            continue;
        };
        if *codec != OggCodec::Opus || start.is_some() || p.data.starts_with(b"OpusTags") {
            continue;
        }
        *samples = samples.saturating_add(opus_samples(p.data));
        if let Some(granule) = p.granule {
            // A stream's last page may end short of its packets (RFC 7845, 4), so a stream
            // whose audio all ends there starts at 0, as ffprobe gives it.
            let at = i64::try_from(granule)
                .ok()
                .map(|g| g.saturating_sub(*samples));
            *start = Some(if p.last { Some(0) } else { at });
        }
        if streams
            .iter()
            .all(|s| s.1 != OggCodec::Opus || s.3.is_some())
        {
            break;
        }
    }
    let mut earliest: Option<i64> = None;
    for (_, codec, _, start) in &streams {
        let ns = match codec {
            OggCodec::Flac => 0,
            OggCodec::Opus => {
                let Some(Some(samples)) = *start else {
                    return Ok(None);
                };
                let Ok(ns) = i64::try_from(i128::from(samples) * 1_000_000_000 / 48_000) else {
                    return Ok(None);
                };
                ns
            }
            _ => return Ok(None),
        };
        earliest = Some(earliest.map_or(ns, |e| e.min(ns)));
    }
    Ok(earliest)
}

/// How many samples at 48 kHz an Opus packet holds, from its TOC byte (RFC 6716, 3.1): its
/// configuration's frame length times its frame count.
fn opus_samples(packet: &[u8]) -> i64 {
    let Some(&toc) = packet.first() else {
        return 0;
    };
    let config = toc >> 3;
    let frame = match (config, config % 4) {
        // SILK: 10, 20, 40 and 60 ms.
        (0..=11, 0) => 480,
        (0..=11, 1) => 960,
        (0..=11, 2) => 1920,
        (0..=11, _) => 2880,
        // Hybrid: 10 and 20 ms.
        (12..=15, 0 | 2) => 480,
        (12..=15, _) => 960,
        // CELT: 2.5, 5, 10 and 20 ms.
        (_, 0) => 120,
        (_, 1) => 240,
        (_, 2) => 480,
        (_, _) => 960,
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => packet.get(1).map_or(0, |&b| i64::from(b & 0x3F)),
    };
    frame * frames
}
