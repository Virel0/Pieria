//! Describing an MPEG program stream (`.mpg`, `.mpeg`, `.vob`): its streams with their codecs,
//! each from its own first packets and, for DVD's private streams, its number, and its timing
//! from their presentation times.
//!
//! What can't be told is named `ps.` and its number in hex, for the fallback to read, DVD's
//! navigation packets among them (`ps.1BF`), which ffprobe lists as a stream too.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::{ac3, dts, latm, lpcm_dvd, mpeg2, nal};
use pieria_ts::Payload;
use pieria_ts::ps::{self, ProgramStream, Stream as PsStream};

use crate::mkv::bit_rate;
use crate::report::{Container, Details, Report, SCHEMA, Stream, Subtitle};
use crate::ts::duration::{last_frame, packet_duration};
use crate::{Codec, audio, bit_rates, rates, ts, video};

/// The presentation clock's ticks per second.
const CLOCK: u64 = 90_000;
/// How much of a video stream is read for its first sequence header: first a little, where most
/// have it, then as much as a recording cut between two may need.
const VIDEO_READS: [usize; 2] = [64 * 1024, 4 * 1024 * 1024];

/// Describes the program stream in `source`, within `limits`.
pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let file = ps::read(source, limits)?;
    let mut streams = Vec::new();
    // Where each stream ends, in ticks, its last packet's length counted.
    let mut ends = Vec::new();
    for s in &file.streams {
        let own: Vec<&Payload> = s.first.iter().collect();
        let joined: Vec<u8> = own.iter().flat_map(|p| p.data.iter().copied()).collect();
        let (codec, details) = describe(source, &file, s, &joined)?;
        let after = match &details {
            Details::Subtitle(_) | Details::Other => 0,
            Details::Video(v) => v.frame_rate.map_or(0, |(n, d)| {
                CLOCK.saturating_mul(d).checked_div(n).unwrap_or(0)
            }),
            Details::Audio(_) if codec == Codec::Pcm => lpcm_packet(s).unwrap_or(0),
            Details::Audio(_) => last_frame(&codec, &details, &own)
                .or_else(|| packet_duration(&own))
                .unwrap_or(0),
        };
        let end = s
            .last_pts
            .map(|t| t.saturating_add(i64::try_from(after).unwrap_or(0)));
        ends.push(end);
        streams.push(Stream {
            index: streams.len(),
            id: u64::from(s.id),
            language: None,
            title: None,
            default: false,
            forced: false,
            hearing_impaired: None,
            visual_impaired: None,
            commentary: None,
            duration_ns: span(s.first_pts, end),
            bit_rate: bit_rates::from_headers(&codec, Some(&joined), &details),
            codec,
            details,
        });
    }
    let start = file.streams.iter().filter_map(|s| s.first_pts).min();
    let duration_ns = span(start, ends.into_iter().flatten().max());
    Ok(Report {
        dts_hd_header: None,
        schema: SCHEMA,
        container: Container::MpegPs,
        duration_ns,
        start_ns: start.map(ticks_ns),
        bit_rate: bit_rate(source.size(), duration_ns),
        streams,
        chapters: Vec::new(),
        attachments: Vec::new(),
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// Ticks of the timeline in nanoseconds.
pub(crate) fn ticks_ns(ticks: i64) -> i64 {
    i64::try_from(i128::from(ticks) * 1_000_000_000 / i128::from(CLOCK)).unwrap_or(i64::MAX)
}

/// The nanoseconds from one time to a later one.
fn span(from: Option<i64>, to: Option<i64>) -> Option<u64> {
    u64::try_from(ticks_ns(to?.saturating_sub(from?)))
        .ok()
        .filter(|ns| *ns > 0)
}

/// The ticks an LPCM stream's last packet plays, from its length and the first's header.
fn lpcm_packet(s: &PsStream) -> Option<u64> {
    let header = lpcm_dvd::parse_header(&s.first.first()?.data).ok()?;
    let bits = u64::try_from(s.last_len.saturating_sub(lpcm_dvd::HEADER)).ok()? * 8;
    let sample = u64::from(header.bits) * u64::from(header.channels);
    (bits * CLOCK).checked_div(sample * u64::from(header.sample_rate))
}

/// A stream's codec and details, from its number and its first packets' data, `first`.
fn describe<S: Source + ?Sized>(
    source: &S,
    file: &ProgramStream,
    s: &PsStream,
    first: &[u8],
) -> Result<(Codec, Details), Error> {
    let other = Codec::Other(format!("ps.{:02X}", s.id));
    let codec = match s.id {
        0x1E0..=0x1EF => return video_stream(source, file, s.id, other),
        0x20..=0x3F => {
            return Ok((Codec::VobSub, Details::Subtitle(Subtitle { text: false })));
        }
        0x1C0..=0x1DF => mpeg_or_aac(first),
        // Named by their numbers, as ffprobe names them, but E-AC-3 by its frames.
        0x80..=0x87 if ts::has_eac3(first) => Some(Codec::Eac3),
        0x80..=0x87 => Some(Codec::Ac3),
        0x88..=0x8F | 0x98..=0x9F => Some(Codec::Dts),
        0xA0..=0xAF => lpcm_dvd::parse_header(first).ok().map(|_| Codec::Pcm),
        // Numbers DVD doesn't use: by the frames alone.
        0xB0..=0xCF if ts::has_eac3(first) => Some(Codec::Eac3),
        0xB0..=0xCF if ac3::parse_syncframe(first).is_ok() => Some(Codec::Ac3),
        0xB0..=0xCF if dts::parse_core(first).is_ok() => Some(Codec::Dts),
        _ => None,
    };
    let Some(codec) = codec else {
        return Ok((other, Details::Other));
    };
    let first = match codec {
        Codec::Mp1 | Codec::Mp2 | Codec::Mp3 => first
            .get(mpeg_audio_start(first).unwrap_or(0)..)
            .unwrap_or(first),
        _ => first,
    };
    let setup = match codec {
        Codec::Pcm => audio::Setup::DvdLpcm(first),
        _ => audio::Setup::None,
    };
    let frames: Vec<&[u8]> = match codec {
        Codec::Aac => ts::adts_frames(first),
        Codec::AacLatm => latm::loas_elements(first).collect(),
        _ => vec![first],
    };
    let details = audio::audio(&codec, setup, &frames, ts::none());
    Ok((codec, Details::Audio(details)))
}

/// An MPEG audio stream's codec: the layer of its first frame that another follows, or AAC
/// where ADTS or LOAS frames open it.
fn mpeg_or_aac(first: &[u8]) -> Option<Codec> {
    if pieria_headers::aac::parse_adts(first).is_ok() {
        return Some(Codec::Aac);
    }
    if ts::starts_loas(first) {
        return Some(Codec::AacLatm);
    }
    let header = pieria_mp3::Header::parse(first.get(mpeg_audio_start(first)?..)?).ok()?;
    Some(match header.layer {
        1 => Codec::Mp1,
        2 => Codec::Mp2,
        _ => Codec::Mp3,
    })
}

/// Where the first MPEG audio frame that another follows starts, as a file cut from a longer one
/// starts within a frame, and its packets don't say where the next is.
fn mpeg_audio_start(data: &[u8]) -> Option<usize> {
    let header = |at: usize| {
        let h = pieria_mp3::Header::parse(data.get(at..)?).ok()?;
        (h.frame_length() > 0).then_some(h)
    };
    (0..data.len()).find(|&at| {
        header(at).is_some_and(|h| {
            header(at + h.frame_length())
                .is_some_and(|next| (next.layer, next.sample_rate()) == (h.layer, h.sample_rate()))
        })
    })
}

/// A video stream's codec and details, from its first sequence header.
fn video_stream<S: Source + ?Sized>(
    source: &S,
    file: &ProgramStream,
    id: u16,
    other: Codec,
) -> Result<(Codec, Details), Error> {
    for most in VIDEO_READS {
        let mut data: Vec<u8> = Vec::new();
        ps::each_chunk(source, file, id, |c| {
            data.extend_from_slice(c.data);
            Ok(if data.len() < most {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        })?;
        if let Some((codec, facts)) = sequence(&data) {
            let mut v = ts::video_from(&codec, &facts, &data);
            v.average_frame_rate = facts
                .frame_rate
                .and_then(|(n, d)| rates::nearest(n.into(), d.into(), rates::WIDE));
            return Ok((codec, Details::Video(v)));
        }
        if data.len() < most {
            break;
        }
    }
    Ok((other, Details::Other))
}

/// The video codec whose sequence header or parameter set `data` holds first, and what it says:
/// MPEG-2's sequence header has an extension after it, which MPEG-1's doesn't.
fn sequence(data: &[u8]) -> Option<(Codec, video::Facts)> {
    if let Ok(Some(s)) = mpeg2::find_sequence(data) {
        return Some(if s.profile_and_level.is_some() {
            (Codec::Mpeg2Video, video::mpeg2(data).unwrap_or_default())
        } else {
            (Codec::Mpeg1Video, video::Facts::default())
        });
    }
    let units = nal::annex_b(data);
    let of = |matches: fn(u8) -> bool, read: fn(&[u8]) -> Option<video::Facts>| {
        units
            .iter()
            .filter(|u| u.first().is_some_and(|&b| matches(b)))
            .find_map(|u| read(u))
    };
    of(|b| b & 0x1F == 7, video::h264_sps)
        .map(|f| (Codec::H264, f))
        .or_else(|| of(|b| b >> 1 & 0x3F == 33, video::hevc_sps).map(|f| (Codec::Hevc, f)))
}

#[cfg(test)]
mod tests;
