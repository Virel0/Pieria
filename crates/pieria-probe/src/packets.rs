//! One stream's packets within given stretches of time, as ffprobe's `-show_packets` with
//! `-read_intervals` lists them: each packet's presentation and decode times and whether it's a
//! keyframe, in decode order, from the keyframe at or before each stretch's start.
//!
//! Each stretch is read from a seek point, not from the file's start, where the container
//! allows it: Matroska from the cue point at or before the start, MP4 and AVI from their
//! indexes, held in memory, and a transport stream, which has no index, from a byte position
//! found by bisection and a scan of a bounded stretch from it
//! (`docs/decisions/packet-intervals.md`). The times are on the file's own timeline, the same
//! as [`crate::Report::start_ns`] and [`crate::keyframes`]'.

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::keyframes::{HEAD, held_by, on_movie, pick, whole_fragments};
use crate::report::{Container, Details, SCHEMA};
use crate::{Codec, Stream};

mod reading;
#[cfg(test)]
mod tests;
mod ts;

use reading::{Raw, Reading};

/// One stream's packets within the stretches asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PacketList {
    /// [`SCHEMA`], the version of these types.
    pub schema: u32,
    /// The stream's place in the report's streams.
    pub stream: usize,
    /// The file's start time, as the report gives it.
    pub start_ns: Option<i64>,
    /// The packets, each stretch's in decode order, one stretch after another.
    pub packets: Vec<Packet>,
}

/// One packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Packet {
    /// When it's shown, in nanoseconds on the file's timeline; AVI stores none.
    pub pts_ns: Option<i64>,
    /// When it's decoded, in nanoseconds: as MP4 and transport streams store it, as AVI's frame
    /// count gives it, and for Matroska, which stores none, worked out from the presentation
    /// times and the stream's reorder count.
    pub dts_ns: Option<i64>,
    /// Whether decoding can start from it.
    pub keyframe: bool,
}

/// A stretch of time to read packets in, as ffprobe's `-read_intervals` gives one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    /// Where to start, in nanoseconds on the file's timeline: the reading starts at the
    /// keyframe at or before it, or at the stream's first keyframe if none is. `None` starts at
    /// the stream's first packet.
    pub start_ns: Option<i64>,
    /// Where to stop.
    pub end: End,
}

/// Where a stretch stops: before the first packet, in decode order, it doesn't take in. A
/// packet's time is its presentation time, or its decode time where it has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// At the stream's end.
    Open,
    /// Before the first packet at or after this time, in nanoseconds.
    At(i64),
    /// Before the first packet this many nanoseconds or more after the stretch's first packet.
    After(i64),
    /// After this many packets.
    Packets(u64),
}

/// The packets of the stream at `stream` in the file's report (or its first video stream when
/// `stream` is None) within each of `intervals`, within `limits`.
pub fn packets<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stream: Option<usize>,
    intervals: &[Interval],
) -> Result<PacketList, Error> {
    let report = crate::probe(source, limits)?;
    let (index, s) = pick(&report, stream)?;
    // Each container is read once, its index kept for every stretch.
    let readings = match report.container {
        Container::Matroska | Container::WebM => matroska(source, s, intervals, limits)?,
        Container::Mp4 | Container::QuickTime => mp4(source, s, intervals, limits)?,
        Container::MpegTs => ts::read(source, s, intervals, limits)?,
        Container::Avi => avi(source, s, intervals, limits)?,
        _ => {
            return Err(Error::Unsupported {
                at: 0,
                what: "packets of a container without an index or packet times",
            });
        }
    };
    let mut packets = Vec::new();
    for reading in readings {
        let total = u64::try_from(packets.len().saturating_add(reading.len())).unwrap_or(u64::MAX);
        limits.elements(total, 0)?;
        packets.extend(reading.into_packets(decode_times(&report.container, s)));
    }
    Ok(PacketList {
        schema: SCHEMA,
        stream: index,
        start_ns: report.start_ns,
        packets,
    })
}

/// How a Matroska stream's decode times are worked out: its reorder count and frame duration,
/// none held back for audio and subtitles. `None` for other containers, which store them, and
/// for video whose reorder count isn't known.
fn decode_times(container: &Container, s: &Stream) -> Option<(u32, Option<i64>)> {
    if !matches!(container, Container::Matroska | Container::WebM) {
        return None;
    }
    match &s.details {
        Details::Video(v) => {
            let frame = v.frame_rate.and_then(|(n, d)| {
                let ns = u128::from(d)
                    .checked_mul(1_000_000_000)?
                    .checked_div(u128::from(n))?;
                i64::try_from(ns).ok()
            });
            Some((v.reorder_frames?, frame))
        }
        _ => Some((0, None)),
    }
}

/// How many packets past a stretch's end are read to work out decode times.
fn ahead(container: &Container, s: &Stream) -> usize {
    decode_times(container, s).map_or(0, |(r, _)| usize::try_from(r).unwrap_or(0))
}

fn matroska<S: Source + ?Sized>(
    source: &S,
    s: &Stream,
    intervals: &[Interval],
    limits: &Limits,
) -> Result<Vec<Reading>, Error> {
    let mkv = pieria_mkv::read(source, limits)?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let cues: Vec<pieria_mkv::CuePoint> = pieria_mkv::read_cues(source, &mkv, limits)?
        .into_iter()
        .filter(|c| c.track == s.id)
        .collect();
    let mut readings = Vec::with_capacity(intervals.len());
    for interval in intervals {
        let from = interval.start_ns.and_then(|start| {
            cues.iter()
                .filter(|c| i64::try_from(c.time).is_ok_and(|t| t.saturating_mul(scale) <= start))
                .max_by_key(|c| c.time)
                .map(|c| c.cluster_at)
        });
        let mut reading = Reading::new(*interval, ahead(&Container::Matroska, s), true, *limits);
        let ended = pieria_mkv::each_frame(source, &mkv, &[s.id], from, limits, |f| {
            reading.push(Raw {
                pts: Some(f.timestamp.saturating_mul(scale)),
                dts: None,
                key: f.keyframe,
            })
        });
        if mkv.cut_short(source, &ended).is_none() {
            ended?;
        }
        reading.finish()?;
        readings.push(reading);
    }
    Ok(readings)
}

fn mp4<S: Source + ?Sized>(
    source: &S,
    s: &Stream,
    intervals: &[Interval],
    limits: &Limits,
) -> Result<Vec<Reading>, Error> {
    let movie = pieria_mp4::read(source, limits)?;
    let track = movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == s.id)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the movie doesn't have",
        })?;
    let raw = |sample: &pieria_mp4::Sample| Raw {
        pts: Some(on_movie(&movie, track, sample.presentation_time)),
        dts: Some(on_movie(
            &movie,
            track,
            i64::try_from(sample.decode_time).unwrap_or(i64::MAX),
        )),
        key: sample.sync,
    };
    // The sample tables are in memory: walking them to the start reads nothing from the file.
    // Fragments are listed once, their headers read, not their samples' data.
    let held = held_by(source);
    let mut fragmented = Vec::new();
    if movie.fragmented {
        for f in whole_fragments(source, &movie, limits) {
            let f = f?;
            if u64::from(f.track) == s.id {
                let held = u64::try_from(fragmented.len()).unwrap_or(u64::MAX);
                limits.elements(held.saturating_add(1), 0)?;
                fragmented.push(raw(&f.sample));
            }
        }
    }
    let mut readings = Vec::with_capacity(intervals.len());
    for interval in intervals {
        let mut reading = Reading::new(*interval, 0, true, *limits);
        let mut stopped = false;
        for sample in pieria_mp4::samples(&track.sample_tables)? {
            let sample = sample?;
            // The tables of a file cut short list what it no longer holds.
            if held(sample.offset, sample.size) && reading.push(raw(&sample))?.is_break() {
                stopped = true;
                break;
            }
        }
        for &f in fragmented.iter().take_while(|_| !stopped) {
            if reading.push(f)?.is_break() {
                break;
            }
        }
        reading.finish()?;
        readings.push(reading);
    }
    Ok(readings)
}

/// An AVI stream's packets from its index: decode times from the frame count, no
/// presentation times, as AVI stores none and ffprobe gives none.
fn avi<S: Source + ?Sized>(
    source: &S,
    s: &Stream,
    intervals: &[Interval],
    limits: &Limits,
) -> Result<Vec<Reading>, Error> {
    let file = pieria_avi::read(source, limits)?;
    let index = pieria_avi::read_index(source, &file, limits)?;
    let place = usize::try_from(s.id).unwrap_or(usize::MAX);
    let (Some(stream), Some(entries)) = (file.streams.get(place), index.streams.get(place)) else {
        return Err(Error::Invalid {
            at: 0,
            what: "a stream the file doesn't have",
        });
    };
    let (scale, rate) = (u128::from(stream.scale), u128::from(stream.rate.max(1)));
    let ns = |ticks: u64| i64::try_from(u128::from(ticks) * scale * 1_000_000_000 / rate).ok();
    let mut clock = pieria_avi::Timeline::new(stream);
    let mut chunks = Vec::new();
    for e in entries {
        let Some((at, _)) = clock.place(e.size) else {
            continue;
        };
        // An empty chunk shows the last frame again: it takes its time, but isn't a packet.
        if e.size > 0 {
            chunks.push((e, ns(at)));
        }
    }
    // Whether a chunk the index doesn't mark is a keyframe takes its first bytes: read once.
    let mut keys: Vec<Option<bool>> = chunks.iter().map(|(e, _)| e.keyframe).collect();
    let mut readings = Vec::with_capacity(intervals.len());
    for interval in intervals {
        let mut reading = Reading::new(*interval, 0, true, *limits);
        for (&(e, dts), key) in chunks.iter().zip(keys.iter_mut()) {
            let key = match *key {
                Some(key) => key,
                None => {
                    let len = usize::try_from(e.size).unwrap_or(HEAD).min(HEAD);
                    let mut head = vec![0; len];
                    read_exact_at(source, e.offset, &mut head)?;
                    *key.insert(pieria_avi::is_keyframe(stream, &head))
                }
            };
            let raw = Raw {
                pts: None,
                dts,
                key,
            };
            if reading.push(raw)?.is_break() {
                break;
            }
        }
        reading.finish()?;
        readings.push(reading);
    }
    Ok(readings)
}

/// Whether a packet's data starts a keyframe by its codec's headers, for video in H.264, HEVC,
/// MPEG-1, MPEG-2 or VC-1. Other video codecs say no here, so that only a muxer's random access marks
/// tell their keyframes. Every packet of other streams is one.
fn is_key(codec: &Codec, details: &Details, data: &[u8]) -> bool {
    use pieria_headers::{h264, hevc, mpeg2, vc1};
    if !matches!(details, Details::Video(_)) {
        return true;
    }
    match codec {
        Codec::H264 => h264::starts_keyframe(data),
        Codec::Hevc => hevc::starts_keyframe(data),
        Codec::Mpeg1Video | Codec::Mpeg2Video => mpeg2::starts_keyframe(data),
        Codec::Vc1 => vc1::starts_keyframe(data),
        _ => false,
    }
}
