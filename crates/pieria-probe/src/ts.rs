//! Describing an MPEG transport stream (`.ts`, `.m2ts`): its streams with their codecs, from
//! the program maps and each stream's first PES packets, and its timing from their
//! presentation times.
//!
//! A stream's codec comes from its stream type where ITU-T H.222.0 names one (0x11 AAC in LATM,
//! described from its LOAS frames), MPEG audio's with the layer its first frame header gives.
//! Other types, as Blu-ray's private ones and DVB's private data, are told by their first
//! packets, each codec by its own specification's sync word and header, or by a registration
//! descriptor's format identifier. What can't be told so is named by its stream type, for the
//! fallback to read.

use pieria_core::{Error, Limits, Source};
use pieria_headers::{ac3, dolby_vision, dts, dts_hd, dts_uhd, latm, lpcm_bluray, nal, truehd};
use pieria_ts::{Payload, Stream as TsStream, TransportStream};

use crate::mkv::{bit_rate, snap};
use crate::report::{
    AudioProfile, Container, Details, DolbyVision, Hdr, Report, SCHEMA, Stream, Subtitle, Video,
};
use crate::{Codec, audio, video};

/// How many of each stream's first PES packets are read: enough for a video stream's frame
/// rate from their times, and for an audio stream's frames that come in more than one.
const PAYLOADS: usize = 8;

/// The 33-bit presentation clock's ticks per second.
const CLOCK: u64 = 90_000;
const CLOCK_MASK: u64 = (1 << 33) - 1;

/// Describes the transport stream in `source`, within `limits`.
pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let payloads = pieria_ts::first_payloads(source, &ts, PAYLOADS, limits)?;
    let mut listed: Vec<&TsStream> = Vec::new();
    for s in ts.programs.iter().flat_map(|p| &p.streams) {
        if !listed.iter().any(|l| l.pid == s.pid) {
            listed.push(s);
        }
    }
    let mut streams = Vec::new();
    let mut video = Vec::new();
    let mut last_frames = Vec::new();
    for s in &listed {
        let own: Vec<&Payload> = payloads.iter().filter(|p| p.pid == s.pid).collect();
        let purpose = dvb::purpose(s);
        for (i, (codec, details)) in describe(&ts, s, &own).into_iter().enumerate() {
            if matches!(details, Details::Video(_)) {
                video.push(s.pid);
            }
            // A TrueHD stream's AC-3 core shares its packets, which ffprobe counts as TrueHD.
            if i == 0
                && let Some(ticks) = last_frame(&codec, &details, &own)
            {
                last_frames.push((s.pid, ticks));
            }
            streams.push(Stream {
                index: streams.len(),
                id: u64::from(s.pid),
                codec,
                language: s
                    .language
                    .clone()
                    .or_else(|| dvb::subtitle_language(s))
                    .filter(|l| !l.is_empty() && l != "und"),
                title: None,
                default: false,
                forced: false,
                hearing_impaired: purpose.hearing_impaired,
                visual_impaired: purpose.visual_impaired,
                commentary: purpose.commentary,
                details,
            });
        }
    }
    let duration_ns = duration_ns(&listed, &payloads, &video, &last_frames);
    // Every stream counts, as their times share one clock and ffprobe counts them all.
    let start_ns = listed.iter().filter_map(|s| s.first_pts).min().map(|t| {
        i64::try_from(u128::from(t) * 1_000_000_000 / u128::from(CLOCK)).unwrap_or(i64::MAX)
    });
    Ok(Report {
        schema: SCHEMA,
        container: Container::MpegTs,
        duration_ns,
        start_ns,
        bit_rate: bit_rate(source.size(), duration_ns),
        streams,
        chapters: Vec::new(),
        attachments: Vec::new(),
    })
}

/// A stream's codec and details. A Blu-ray TrueHD stream carries an AC-3 stream alongside in
/// the same packets, and gives that as a second.
fn describe(ts: &TransportStream, s: &TsStream, own: &[&Payload]) -> Vec<(Codec, Details)> {
    let first = own.first().map(|p| p.data.as_slice()).unwrap_or_default();
    let codec = codec(ts, s, own);
    match codec {
        Codec::H264 | Codec::Hevc | Codec::Mpeg1Video | Codec::Mpeg2Video | Codec::Mpeg4Part2 => {
            let v = video_details(&codec, s, own, first);
            vec![(codec, Details::Video(v))]
        }
        Codec::TrueHd => {
            let core = own.iter().find_map(|p| ac3_frames(&p.data).0);
            let thd = own
                .iter()
                .map(|p| ac3_frames(&p.data).1)
                .find(|rest| truehd::find_major_sync(rest).ok().flatten().is_some())
                .into_iter()
                .collect::<Vec<_>>();
            let mut out = vec![(
                Codec::TrueHd,
                Details::Audio(audio::audio(
                    &Codec::TrueHd,
                    audio::Setup::None,
                    thd.as_slice(),
                    none(),
                )),
            )];
            if let Some(core) = core {
                out.push((
                    Codec::Ac3,
                    Details::Audio(audio::audio(
                        &Codec::Ac3,
                        audio::Setup::None,
                        &[core],
                        none(),
                    )),
                ));
            }
            out
        }
        Codec::Pcm => {
            let a = audio::audio(&codec, audio::Setup::BluRayLpcm(first), &[], none());
            vec![(codec, Details::Audio(a))]
        }
        Codec::Aac
        | Codec::Ac3
        | Codec::Eac3
        | Codec::Dts
        | Codec::DtsUhd
        | Codec::Opus
        | Codec::Mp3
        | Codec::Mp2
        | Codec::Mp1 => {
            // An audio stream's first frames may span its first two packets, as DTS-HD's
            // extension does on Blu-ray.
            let joined: Vec<u8> = own
                .iter()
                .take(2)
                .flat_map(|p| p.data.iter().copied())
                .collect();
            // AAC's ADTS frames, one by one, from all the first packets: whether SBR is there
            // shows only across several.
            let adts: Vec<u8>;
            let frames: Vec<&[u8]> = if codec == Codec::Aac {
                adts = own.iter().flat_map(|p| p.data.iter().copied()).collect();
                adts_frames(&adts)
            } else {
                vec![joined.as_slice()]
            };
            let mut a = audio::audio(&codec, audio::Setup::None, &frames, none());
            if codec == Codec::Aac && dvb::he_aac_v2(s) {
                a.profile = Some(AudioProfile::HeAacV2);
                a.channels = Some(2);
            }
            vec![(codec, Details::Audio(a))]
        }
        Codec::AacLatm => {
            // LATM's elements from its LOAS frames, from all the first packets, as for ADTS.
            let data: Vec<u8> = own.iter().flat_map(|p| p.data.iter().copied()).collect();
            let elements: Vec<&[u8]> = latm::loas_elements(&data).collect();
            let mut a = audio::audio(&codec, audio::Setup::None, &elements, none());
            if dvb::he_aac_v2(s) {
                a.profile = Some(AudioProfile::HeAacV2);
                a.channels = Some(2);
            }
            vec![(codec, Details::Audio(a))]
        }
        Codec::DvbSub => vec![(codec, Details::Subtitle(Subtitle { text: false }))],
        _ => vec![(codec, Details::Other)],
    }
}

/// The ADTS frames `data` holds one after another, as far as their lengths lead.
fn adts_frames(data: &[u8]) -> Vec<&[u8]> {
    let mut frames = Vec::new();
    let mut rest = data;
    while let Ok(h) = pieria_headers::aac::parse_adts(rest) {
        let Some((frame, after)) = rest.split_at_checked(h.frame_length) else {
            break;
        };
        frames.push(frame);
        rest = after;
    }
    frames
}

/// No container facts: a transport stream's tables carry none for audio.
fn none() -> audio::Container {
    audio::Container {
        sample_rate: None,
        channels: None,
        bit_depth: None,
    }
}

/// The codec of stream `s`, from its type, registration and first packets.
fn codec(ts: &TransportStream, s: &TsStream, own: &[&Payload]) -> Codec {
    // H.222.0, table 2-34.
    match s.stream_type {
        0x01 => return Codec::Mpeg1Video,
        0x02 => return Codec::Mpeg2Video,
        0x0F => return aac_framing(Codec::Aac, own),
        0x10 => return Codec::Mpeg4Part2,
        0x11 => return aac_framing(Codec::AacLatm, own),
        0x1B => return Codec::H264,
        0x24 => return Codec::Hevc,
        _ => {}
    }
    match s.registration.as_ref() {
        Some(b"Opus") => return Codec::Opus,
        Some(b"HEVC") => return Codec::Hevc,
        _ => {}
    }
    if s.descriptors
        .iter()
        .any(|d| d.tag == 0x7F && d.data.first() == Some(&dts_uhd::TS_DESCRIPTOR_TAG.1))
    {
        return Codec::DtsUhd;
    }
    if let Some(named) = dvb::codec(s) {
        return if named == Codec::Aac {
            aac_framing(named, own)
        } else {
            named
        };
    }
    let blu_ray = ts.packet_size == 192 || s.registration.as_ref() == Some(b"HDMV");
    if s.stream_type == 0x80 && blu_ray {
        return Codec::Pcm;
    }
    let other = Codec::Other(format!("ts.{:02X}", s.stream_type));
    // MPEG-1 and MPEG-2 audio (types 0x03, 0x04): the layer of the first packet's frame
    // header, as observed (`docs/observations/mp3-layout.md`, `mp2-layout.md`).
    if matches!(s.stream_type, 0x03 | 0x04) {
        let first = own.first().map(|p| p.data.as_slice()).unwrap_or_default();
        return match pieria_mp3::Header::parse(first).map(|h| h.layer) {
            Ok(1) => Codec::Mp1,
            Ok(2) => Codec::Mp2,
            Ok(_) => Codec::Mp3,
            Err(_) => other,
        };
    }
    // Private and user types: the first packets tell, by the codecs' own sync words.
    if own.is_empty() {
        return other;
    }
    // ffprobe named LOAS frames data under type 0x05 (private sections) and AC-3 under 0x81, so
    // LATM isn't looked for there (`docs/observations/aac-latm.md`).
    sniff(own)
        .filter(|c| *c != Codec::AacLatm || !matches!(s.stream_type, 0x05 | 0x81))
        .unwrap_or(other)
}

/// AAC in ADTS or in LATM, as the first packet's frames show, whatever the stream type or DVB's
/// AAC descriptor says, as ffprobe tells them (`docs/observations/aac-latm.md`): `named` where
/// they show neither.
fn aac_framing(named: Codec, own: &[&Payload]) -> Codec {
    let Some(first) = own.first().map(|p| p.data.as_slice()) else {
        return named;
    };
    if pieria_headers::aac::parse_adts(first).is_ok() {
        Codec::Aac
    } else if starts_loas(first) {
        Codec::AacLatm
    } else {
        named
    }
}

/// Whether `data` starts with a LOAS frame that the packet's end or another frame's sync word
/// follows.
fn starts_loas(data: &[u8]) -> bool {
    matches!(
        latm::scan_loas(data, false, true),
        latm::Scan::Frame { skipped: 0, .. }
    )
}

/// The codec the first packets' sync words name.
fn sniff(own: &[&Payload]) -> Option<Codec> {
    let first = own.first()?.data.as_slice();
    if own.iter().any(|p| {
        truehd::find_major_sync(ac3_frames(&p.data).1)
            .ok()
            .flatten()
            .is_some()
    }) {
        return Some(Codec::TrueHd);
    }
    if ac3::parse_syncframe(first).is_ok() {
        // E-AC-3 if any of the first packets' frames is E-AC-3, as Blu-ray carries it after an
        // AC-3 frame.
        let enhanced = own.iter().any(|p| has_eac3(&p.data));
        return Some(if enhanced { Codec::Eac3 } else { Codec::Ac3 });
    }
    if dts::parse_core(first).is_ok() || dts_hd::parse_substream(first).is_ok() {
        return Some(Codec::Dts);
    }
    if dts_uhd::parse_frame(first).is_ok() {
        return Some(Codec::DtsUhd);
    }
    if pieria_headers::aac::parse_adts(first).is_ok() {
        return Some(Codec::Aac);
    }
    if starts_loas(first) {
        return Some(Codec::AacLatm);
    }
    None
}

/// The AC-3 or E-AC-3 frames `data` starts with: the first one, and what follows them all.
fn ac3_frames(data: &[u8]) -> (Option<&[u8]>, &[u8]) {
    let mut first = None;
    let mut rest = data;
    while let Ok(frame) = ac3::parse_syncframe(rest) {
        let size = frame_size(&frame);
        let Some((frame, after)) = rest.split_at_checked(size).filter(|_| size > 0) else {
            break;
        };
        first.get_or_insert(frame);
        rest = after;
    }
    (first, rest)
}

/// Whether any frame in `data` is E-AC-3.
fn has_eac3(data: &[u8]) -> bool {
    let mut rest = data;
    while let Ok(frame) = ac3::parse_syncframe(rest) {
        if matches!(frame, ac3::SyncFrame::Eac3(_)) {
            return true;
        }
        let size = frame_size(&frame);
        match rest.get(size..).filter(|_| size > 0) {
            Some(after) => rest = after,
            None => return false,
        }
    }
    false
}

fn frame_size(frame: &ac3::SyncFrame) -> usize {
    match frame {
        ac3::SyncFrame::Ac3(f) => f.size,
        ac3::SyncFrame::Eac3(f) => f.size,
    }
}

fn video_details(codec: &Codec, s: &TsStream, own: &[&Payload], first: &[u8]) -> Video {
    let units = nal::annex_b(first);
    let facts = match codec {
        Codec::H264 => units
            .iter()
            .find(|u| u.first().is_some_and(|b| b & 0x1F == 7))
            .and_then(|u| video::h264_sps(u)),
        Codec::Hevc => units
            .iter()
            .find(|u| u.first().is_some_and(|b| (b >> 1) & 0x3F == 33))
            .and_then(|u| video::hevc_sps(u)),
        Codec::Mpeg2Video => video::mpeg2(first),
        _ => None,
    }
    .unwrap_or_default();
    let hdr = facts.colour.and_then(|c| match c.transfer {
        16 => Some(Hdr::Pq),
        18 => Some(Hdr::Hlg),
        _ => None,
    });
    Video {
        width: facts.width.unwrap_or(0),
        height: facts.height.unwrap_or(0),
        sample_aspect_ratio: facts.sample_aspect_ratio,
        frame_rate: packet_duration(own)
            .map(|d| snap(CLOCK, d))
            .or(facts.frame_rate.map(|(n, d)| snap(n, d))),
        profile: facts.profile,
        profile_name: facts.profile_name,
        level: facts.level,
        bit_depth: facts.bit_depth,
        chroma: facts.chroma,
        colour: facts.colour,
        hdr,
        dolby_vision: s
            .descriptors
            .iter()
            .find(|d| d.tag == 0xB0)
            .and_then(|d| dolby_vision::parse_ts_descriptor(&d.data).ok())
            .map(|d| DolbyVision {
                profile: d.profile,
                level: d.level,
                compatibility: d.bl_signal_compatibility_id,
            }),
        interlaced: facts.interlaced,
        parameter_sets_in_stream_only: false,
        reorder_frames: facts.reorder_frames,
    }
}

/// The commonest gap between a stream's first packets' presentation times, in presentation
/// order: a video packet's frame, or the frames an audio packet holds.
fn packet_duration(own: &[&Payload]) -> Option<u64> {
    // Each time as a signed offset from the first packet's, so the 33-bit clock may wrap
    // between them, and a frame shown before the first one (an open GOP's) sorts before it.
    let first = own.iter().find_map(|p| p.pts)?;
    let mut times: Vec<i64> = own
        .iter()
        .filter_map(|p| p.pts)
        .map(|t| {
            let ahead = t.wrapping_sub(first) & CLOCK_MASK;
            i64::try_from(ahead).unwrap_or(0) - if ahead > CLOCK_MASK / 2 { 1 << 33 } else { 0 }
        })
        .collect();
    times.sort_unstable();
    let mut gaps: Vec<(u64, usize)> = Vec::new();
    for gap in times.windows(2).filter_map(|w| match w {
        [a, b] => u64::try_from(b - a).ok(),
        _ => None,
    }) {
        if gap == 0 {
            continue;
        }
        match gaps.iter_mut().find(|(g, _)| *g == gap) {
            Some((_, n)) => *n += 1,
            None => gaps.push((gap, 1)),
        }
    }
    gaps.iter().max_by_key(|(_, n)| *n).map(|(g, _)| *g)
}

/// How far past an audio stream's last PES packet's time ffprobe ends it, in clock ticks
/// rounded down: one frame for codecs whose frames all hold the same samples, AAC (2,048 with
/// SBR), AC-3 and MPEG audio, whatever the packet holds; Blu-ray LPCM's whole packet; nothing
/// for E-AC-3, DTS and Opus
/// (`docs/observations/ts-durations.md`). `None` for the rest, whose packets' spacing counts.
fn last_frame(codec: &Codec, details: &Details, own: &[&Payload]) -> Option<u64> {
    let Details::Audio(a) = details else {
        return None;
    };
    let (samples, rate) = match codec {
        Codec::Aac | Codec::AacLatm => {
            let sbr = matches!(a.profile, Some(AudioProfile::HeAac | AudioProfile::HeAacV2));
            (if sbr { 2048 } else { 1024 }, a.sample_rate?)
        }
        Codec::Ac3 => (1536, a.sample_rate?),
        Codec::Mp1 | Codec::Mp2 | Codec::Mp3 => {
            let header = pieria_mp3::Header::parse(&own.first()?.data).ok()?;
            (u64::try_from(header.samples()).ok()?, header.sample_rate())
        }
        // Blu-ray's packets all hold the same samples, so the first's tell the last's.
        Codec::Pcm => {
            let header = lpcm_bluray::parse_header(&own.first()?.data).ok()?;
            let frame = header.frame_bytes();
            let samples = (frame > 0).then(|| usize::from(header.size) / frame)?;
            (u64::try_from(samples).ok()?, header.sample_rate)
        }
        Codec::Eac3 | Codec::Dts | Codec::Opus => return Some(0),
        _ => return None,
    };
    (rate > 0).then(|| samples * CLOCK / u64::from(rate))
}

/// From the earliest stream's first presentation time to where the latest one's last packet
/// ends. A video packet holds one frame, so where there's video, its streams give the end, each
/// its last time plus its packet duration. Without video, each audio stream's last time plus
/// what [`last_frame`] gives it, as ffprobe counts it, or else its packet duration.
fn duration_ns(
    listed: &[&TsStream],
    payloads: &[Payload],
    video: &[u16],
    last_frames: &[(u16, u64)],
) -> Option<u64> {
    let start = listed.iter().filter_map(|s| s.first_pts).min()?;
    let has_video = listed
        .iter()
        .any(|s| video.contains(&s.pid) && s.last_pts.is_some());
    let end = listed
        .iter()
        .filter(|s| !has_video || video.contains(&s.pid))
        .filter_map(|s| {
            let own: Vec<&Payload> = payloads.iter().filter(|p| p.pid == s.pid).collect();
            let last = s.last_pts?;
            let after = match last_frames.iter().find(|(pid, _)| *pid == s.pid) {
                Some((_, ticks)) if !has_video => *ticks,
                _ => packet_duration(&own).unwrap_or(0),
            };
            Some(((last.wrapping_sub(start)) & CLOCK_MASK) + after)
        })
        .max()?;
    (end > 0).then(|| u64::try_from(u128::from(end) * 1_000_000_000 / u128::from(CLOCK)).ok())?
}

mod dvb;
#[cfg(test)]
mod tests;
