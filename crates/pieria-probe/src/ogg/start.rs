//! When an Ogg file starts, from the granule position of each stream's first audio page.

use pieria_core::{Error, Limits, Source};
use pieria_ogg::{OggCodec, OggReader, Packet, identify};
use pieria_vorbis::PacketLengths;

/// How many of a file's first packets are looked at for its start: past every stream's headers
/// to the first page of each one's audio, which holds up to 255 packets.
const START_PACKETS: usize = 512;

/// What's known of a stream's start.
enum Start {
    /// Its first audio page hasn't ended yet.
    Unread,
    /// Its codec gives none, its headers can't be read or it doesn't fit.
    Unknown,
    At(i64),
}

/// A logical stream of the first link.
struct Beginning {
    serial: u32,
    codec: OggCodec,
    /// Its identification header.
    first: Vec<u8>,
    /// How long its packets are, once its setup header is read, for Vorbis.
    lengths: Option<PacketLengths>,
    /// The samples of its audio packets so far.
    samples: i64,
    start: Start,
}

impl Beginning {
    fn new(p: &Packet<'_>) -> Self {
        let codec = identify(p.data);
        Self {
            serial: p.serial,
            codec,
            first: p.data.get(..super::FIRST_PACKET).unwrap_or(p.data).to_vec(),
            lengths: None,
            samples: 0,
            start: match codec {
                OggCodec::Opus | OggCodec::Vorbis => Start::Unread,
                // As ffprobe gives it, however its granule positions start.
                OggCodec::Flac => Start::At(0),
                _ => Start::Unknown,
            },
        }
    }

    /// Takes the stream's next packet, up to the end of its first audio page.
    fn take(&mut self, p: &Packet<'_>, limits: &Limits) {
        if !matches!(self.start, Start::Unread) {
            return;
        }
        let (samples, rate) = if self.codec == OggCodec::Opus {
            if p.data.starts_with(b"OpusTags") {
                return;
            }
            (opus_samples(p.data), 48_000)
        } else {
            if p.data.starts_with(b"\x03vorbis") {
                return;
            }
            let Some(lengths) = &mut self.lengths else {
                // The setup header, the last before the audio.
                match PacketLengths::new(&self.first, p.data, limits) {
                    Ok(lengths) => self.lengths = Some(lengths),
                    Err(_) => self.start = Start::Unknown,
                }
                return;
            };
            let samples = lengths.count(p.data).unwrap_or(0);
            (i64::from(samples), lengths.sample_rate())
        };
        self.samples = self.samples.saturating_add(samples);
        let Some(granule) = p.granule else {
            return;
        };
        // A stream's last page may end short of its packets (RFC 7845, 4; Vorbis I, A.2), so a
        // stream whose audio all ends there starts at 0, as ffprobe gives it.
        self.start = if p.last {
            Start::At(0)
        } else {
            i64::try_from(granule)
                .ok()
                .map(|g| g.saturating_sub(self.samples))
                // A Vorbis stream's first packet, which plays nothing, usually lies before 0.
                .map(|at| {
                    if self.codec == OggCodec::Vorbis {
                        at.max(0)
                    } else {
                        at
                    }
                })
                .and_then(|at| {
                    let ns = i128::from(at) * 1_000_000_000 / i128::from(rate);
                    i64::try_from(ns).ok()
                })
                .map_or(Start::Unknown, Start::At)
        };
    }
}

/// When the file starts, as ffprobe's `start_time` gives it (`docs/observations/ogg-probe.md`):
/// a stream's first audio page's granule position less the samples of the packets that end on
/// that page, or 0 where that page is the stream's last. Opus's packets are as long as their TOC
/// bytes say (RFC 6716, 3.1), at 48 kHz, the pre-skip kept in; Vorbis's as their block sizes
/// say, the first counting for half its block, and never before 0. FLAC starts at 0. The earliest
/// of the first link's streams, so unknown where any of them is of another codec, where a
/// Vorbis stream's setup header can't be read, and where a stream's start isn't found among the
/// first packets or doesn't fit in nanoseconds.
pub(super) fn start_ns<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<Option<i64>, Error> {
    let mut reader = OggReader::new(source, *limits);
    let mut streams: Vec<Beginning> = Vec::new();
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
            streams.push(Beginning::new(&p));
            continue;
        }
        past_first_pages = true;
        if let Some(stream) = streams.iter_mut().find(|s| s.serial == p.serial) {
            stream.take(&p, limits);
        }
        let known = |s: &Beginning| matches!(s.start, Start::At(_));
        let unknown = |s: &Beginning| matches!(s.start, Start::Unknown);
        if streams.iter().all(known) || streams.iter().any(unknown) {
            break;
        }
    }
    let starts = streams.iter().map(|s| match s.start {
        Start::At(ns) => Some(ns),
        Start::Unread | Start::Unknown => None,
    });
    // The earliest, or none where any is unknown.
    let known: Option<Vec<i64>> = starts.collect();
    Ok(known.and_then(|s| s.into_iter().min()))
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
