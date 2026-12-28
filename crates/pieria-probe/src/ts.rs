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
use pieria_headers::{ac3, dolby_vision, dts, dts_hd, dts_uhd, latm, nal, truehd, vc1};
use pieria_ts::{Payload, Stream as TsStream, TransportStream};

use crate::mkv::{bit_rate, snap};
use crate::report::{
    AudioProfile, Container, Details, DolbyVision, Hdr, Report, SCHEMA, Stream, Subtitle, Video,
};
use crate::{Codec, audio, video};
use duration::{duration_ns, last_frame, packet_duration, stream_duration_ns};
use frame_rate::{average_frame_rate, half_tick_rate};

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
            let tail = if i == 0 {
                last_frame(&codec, &details, &own)
            } else {
                None
            };
            if let Some(ticks) = tail {
                last_frames.push((s.pid, ticks));
            }
            // ffprobe ends a subtitle stream at its last packet's time.
            let after = match details {
                Details::Subtitle(_) => 0,
                _ => tail.or_else(|| packet_duration(&own)).unwrap_or(0),
            };
            let rate = header_bit_rate(&codec, &details, &own);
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
                duration_ns: stream_duration_ns(s, after),
                bit_rate: rate,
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
        dts_hd_header: None,
        schema: SCHEMA,
        container: Container::MpegTs,
        duration_ns,
        start_ns,
        bit_rate: bit_rate(source.size(), duration_ns),
        streams,
        chapters: Vec::new(),
        attachments: Vec::new(),
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// The bit rate a stream's codec headers give, from its first frame: the first packet that
/// starts with an AC-3 or E-AC-3 frame (alone, or before a TrueHD stream's frames in the same
/// packets), with the dependent frames after it, or whatever the first packet starts.
fn header_bit_rate(codec: &Codec, details: &Details, own: &[&Payload]) -> Option<u64> {
    let frame = match codec {
        Codec::Ac3 | Codec::Eac3 => own
            .iter()
            .find(|p| ac3_frames(&p.data).0.is_some())
            .map(|p| p.data.as_slice()),
        // The only PCM a transport stream carries is Blu-ray's.
        Codec::Pcm => return crate::bit_rates::blu_ray_lpcm(details),
        _ => own.first().map(|p| p.data.as_slice()),
    };
    crate::bit_rates::from_headers(codec, frame, details)
}

/// A stream's codec and details. A Blu-ray TrueHD stream carries an AC-3 stream alongside in
/// the same packets, and gives that as a second.
fn describe(ts: &TransportStream, s: &TsStream, own: &[&Payload]) -> Vec<(Codec, Details)> {
    let first = own.first().map(|p| p.data.as_slice()).unwrap_or_default();
    let codec = codec(ts, s, own);
    match codec {
        Codec::H264
        | Codec::Hevc
        | Codec::Mpeg1Video
        | Codec::Mpeg2Video
        | Codec::Mpeg4Part2
        | Codec::Vc1 => {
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
        Codec::DvbSub | Codec::Pgs => vec![(codec, Details::Subtitle(Subtitle { text: false }))],
        _ => vec![(codec, Details::Other)],
    }
}

/// The ADTS frames `data` holds one after another, as far as their lengths lead.
pub(crate) fn adts_frames(data: &[u8]) -> Vec<&[u8]> {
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
pub(crate) fn none() -> audio::Container {
    audio::Container {
        sample_rate: None,
        channels: None,
        bit_depth: None,
    }
}

/// MPEG video as the first packet's sequence header says, or without one as `named`.
fn mpeg_video(named: Codec, own: &[&Payload]) -> Codec {
    let first = own.first().map(|p| p.data.as_slice()).unwrap_or_default();
    video::mpeg_video(named, first)
}

/// The codec of stream `s`, from its type, registration and first packets.
fn codec(ts: &TransportStream, s: &TsStream, own: &[&Payload]) -> Codec {
    // H.222.0, table 2-34.
    match s.stream_type {
        0x01 => return mpeg_video(Codec::Mpeg1Video, own),
        0x02 => return mpeg_video(Codec::Mpeg2Video, own),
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
        Some(b"VC-1") => return Codec::Vc1,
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
    // Blu-ray's presentation graphics, as ffprobe names them.
    if s.stream_type == 0x90 && blu_ray {
        return Codec::Pgs;
    }
    let other = Codec::Other(format!("ts.{:02X}", s.stream_type));
    // Named by type whatever the packets hold, as ffprobe names them: ATSC's AC-3 (E-AC-3 when
    // its frames are) and E-AC-3 (ATSC A/52, annex A), DTS, and private sections, which are
    // data (`docs/observations/ts-stream-types.md`).
    match s.stream_type {
        0x05 => return other,
        0x81 if own.iter().any(|p| has_eac3(&p.data)) => return Codec::Eac3,
        0x81 => return Codec::Ac3,
        0x87 => return Codec::Eac3,
        0x8A => return Codec::Dts,
        _ => {}
    }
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
    sniff(own).unwrap_or(other)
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
pub(crate) fn starts_loas(data: &[u8]) -> bool {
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
    // VC-1's Advanced profile, by a sequence header's start code opening the packet, after any
    // zero bytes annex E.3 lets come first, and a sequence header that reads (SMPTE ST
    // 421:2013, clause 6.1), as a stream starts.
    let opening = first.get(
        first
            .iter()
            .take_while(|&&b| b == 0)
            .count()
            .saturating_sub(2)..,
    );
    if opening.is_some_and(|o| o.starts_with(&[0, 0, 1, vc1::SEQUENCE_HEADER]))
        && vc1::find_stream(first).is_ok_and(|s| s.is_some())
    {
        return Some(Codec::Vc1);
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
pub(crate) fn has_eac3(data: &[u8]) -> bool {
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
        Codec::Mpeg1Video | Codec::Mpeg2Video => video::mpeg2(first),
        // The first packet holding a sequence header, as a stream may start between them.
        Codec::Vc1 => own.iter().find_map(|p| video::vc1_stream(&p.data)),
        _ => None,
    }
    .unwrap_or_default();
    let gap = packet_duration(own);
    let mut v = video_from(codec, &facts, first);
    let half = half_tick_rate(&facts, own, gap);
    v.frame_rate = half
        .or_else(|| gap.map(|d| snap(CLOCK, d)))
        .or(v.frame_rate);
    v.average_frame_rate = half.or_else(|| average_frame_rate(codec, &facts, &units, gap));
    v.dolby_vision = s
        .descriptors
        .iter()
        .find(|d| d.tag == 0xB0)
        .and_then(|d| dolby_vision::parse_ts_descriptor(&d.data).ok())
        .map(|d| DolbyVision {
            profile: d.profile,
            level: d.level,
            compatibility: d.bl_signal_compatibility_id,
        });
    v
}

/// A video stream's details from what its codec's headers say, its base rate among them, and
/// its first frame, `first`.
pub(crate) fn video_from(codec: &Codec, facts: &video::Facts, first: &[u8]) -> Video {
    let hdr = facts.colour.and_then(|c| match c.transfer {
        16 => Some(Hdr::Pq),
        18 => Some(Hdr::Hlg),
        _ => None,
    });
    Video {
        width: facts.width.unwrap_or(0),
        height: facts.height.unwrap_or(0),
        sample_aspect_ratio: facts.sample_aspect_ratio,
        frame_rate: facts.frame_rate.map(|(n, d)| snap(n, d)),
        average_frame_rate: None,
        profile: facts.profile,
        profile_name: facts.profile_name,
        level: facts.level,
        bit_depth: facts.bit_depth,
        chroma: facts.chroma,
        colour: facts.colour,
        hdr,
        hdr10_plus: crate::hdr10_plus::in_frame(codec, first, crate::hdr10_plus::Units::StartCodes),
        dolby_vision: None,
        interlaced: facts.interlaced,
        parameter_sets_in_stream_only: false,
        reorder_frames: facts.reorder_frames,
    }
}

pub(crate) mod duration;
mod dvb;
mod frame_rate;
#[cfg(test)]
mod tests;
