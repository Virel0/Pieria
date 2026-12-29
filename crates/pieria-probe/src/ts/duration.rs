//! A transport stream's duration: from its earliest presentation time to where its last packet
//! ends, as ffprobe counts it.

use pieria_headers::lpcm_bluray;
use pieria_ts::{Payload, Stream as TsStream};

use super::{CLOCK, CLOCK_MASK};
use crate::Codec;
use crate::report::{AudioProfile, Details};

/// The commonest gap between a stream's first packets' presentation times, in presentation
/// order: a video packet's frame, or the frames an audio packet holds.
pub(crate) fn packet_duration(own: &[&Payload]) -> Option<u64> {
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
pub(crate) fn last_frame(codec: &Codec, details: &Details, own: &[&Payload]) -> Option<u64> {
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
/// ends: a video stream's last time plus its packet duration, as its packets hold one frame, and an
/// audio stream's plus what [`last_frame`] gives it, as ffprobe counts it. Where there's video,
/// other streams don't count; without it, they do with their packet duration.
pub(super) fn duration_ns(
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
        .filter_map(|s| {
            let own: Vec<&Payload> = payloads.iter().filter(|p| p.pid == s.pid).collect();
            let last = s.last_pts?;
            let after = match last_frames.iter().find(|(pid, _)| *pid == s.pid) {
                Some((_, ticks)) => *ticks,
                None if has_video && !video.contains(&s.pid) => return None,
                None => packet_duration(&own).unwrap_or(0),
            };
            Some(((last.wrapping_sub(start)) & CLOCK_MASK) + after)
        })
        .max()?;
    (end > 0).then(|| u64::try_from(u128::from(end) * 1_000_000_000 / u128::from(CLOCK)).ok())?
}

/// How long one stream lasts, in nanoseconds: from its first presentation time to its last,
/// across the clock's wrap, plus `after` ticks for its last packet.
pub(super) fn stream_duration_ns(s: &TsStream, after: u64) -> Option<u64> {
    let ticks = (s.last_pts?.wrapping_sub(s.first_pts?) & CLOCK_MASK).saturating_add(after);
    (ticks > 0)
        .then(|| u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(CLOCK)).ok())?
}
