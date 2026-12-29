//! A remux's frames from a Matroska file, on the one clock its tracks share. Video is stored in decode
//! order with presentation times, but for some made from AVI ([`ShownOrder`]); its decode times are
//! worked out ([`DecodeTimes`]).

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::Matroska;

use super::laces::Laces;
use super::{Clock, Packet, Role, Shown, ShownOrder, Start, Wanted};
use crate::DecodeTimes;
use crate::sample_times::Counted;

/// Track `number`'s codec delay in the file's ticks. Frames are shown that much earlier than
/// their blocks say, as ffmpeg gives them: an AAC encoder's priming samples come before 0. The
/// delay is rounded to the nearest tick: AC-3's 256 samples at 44.1 kHz, 5.8 ms, put its first
/// frame at -6 ms. A copy from a later keyframe looks its cue up by the same rounding.
pub(super) fn codec_delay(mkv: &Matroska, number: Option<u64>) -> i64 {
    let ns = number
        .and_then(|n| mkv.tracks.iter().find(|t| t.number == n))
        .map_or(0, |t| t.codec_delay_ns);
    let scale = mkv.info.timestamp_scale.max(1);
    i64::try_from(ns.saturating_add(scale / 2) / scale).unwrap_or(0)
}

/// The clock every track's times are on.
pub(super) fn clock(mkv: &Matroska) -> Result<Clock, Error> {
    let scale = mkv.info.timestamp_scale.max(1);
    match u32::try_from(1_000_000_000 / scale) {
        Ok(timescale) if 1_000_000_000 % scale == 0 => Ok(Clock { timescale }),
        _ => Err(Error::Unsupported {
            at: 0,
            what: "a timestamp scale that isn't a whole fraction of a second",
        }),
    }
}

/// Calls `each` with every frame of `tracks` from `start` on, as [`super::each_packet`] says.
pub(super) fn each<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    mut counted: Option<&mut Counted>,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let clock = clock(mkv)?;
    let default_ns = |number: u64| {
        mkv.tracks
            .iter()
            .find(|t| t.number == number)
            .and_then(|t| t.default_duration_ns)
    };
    let scale = mkv.info.timestamp_scale.max(1);
    let video_duration = tracks.video.and_then(default_ns).map(|ns| ns / scale);
    // Frames laced into one block share its time; each is placed through the block's
    // duration by where it sits in the lace, as ffmpeg places them.
    let laces = Laces::new(tracks.audio.and_then(default_ns), scale);
    let delays = (
        codec_delay(mkv, tracks.video),
        codec_delay(mkv, tracks.audio),
    );
    let (rate_num, rate_den) = tracks.frame_rate;
    // A frame lasts den/num seconds: den * timescale / num ticks.
    let decode_times = if start.is_some() {
        DecodeTimes::new
    } else {
        DecodeTimes::at_file_start
    };
    let mut decode = decode_times(
        tracks.reorder_frames,
        rate_den.saturating_mul(u64::from(clock.timescale)),
        rate_num,
    );
    let numbers: Vec<u64> = tracks.video.into_iter().chain(tracks.audio).collect();
    let track = |t: &&pieria_mkv::Track| Some(t.number) == tracks.video;
    let mut order = ShownOrder::new(mkv.tracks.iter().find(track));
    let mut timed = |f: Shown| {
        let packet = Packet {
            role: Role::Video,
            pts: f.pts,
            dts: 0,
            duration: video_duration,
            keyframe: f.keyframe,
            data: Vec::new(),
        };
        decode.push(f.pts, (packet, f.data))
    };
    let mut stopped = false;
    let mut skip_until = start.map(|s| s.keyframe_pts);
    let ended = pieria_mkv::each_frame(source, mkv, &numbers, start.map(|s| s.at), limits, |f| {
        let video = Some(f.track) == tracks.video;
        let delay = if video { delays.0 } else { delays.1 };
        let timestamp = f.timestamp.saturating_sub(delay);
        if video && skip_until.is_some() {
            if f.keyframe && skip_until == Some(timestamp) {
                skip_until = None;
            } else {
                return Ok(ControlFlow::Continue(()));
            }
        }
        let flow = if video {
            let shown = order.take(Shown {
                pts: timestamp,
                keyframe: f.keyframe,
                data: f.data,
            });
            let mut ready = shown.into_iter().flat_map(&mut timed).collect();
            send_ready(&mut ready, each)?
        } else {
            let (at, duration) = laces.place(f.lace, f.duration)?;
            let pts = timestamp.saturating_add(i64::try_from(at).unwrap_or(i64::MAX));
            let mut packet = Packet {
                role: Role::Audio,
                pts,
                dts: pts,
                duration,
                keyframe: f.keyframe,
                data: f.data,
            };
            // ffmpeg's copy from a later keyframe reads from the keyframe on and counts from
            // the first audio frame after it. Audio stored before the keyframe in its cluster,
            // which that copy skips, keeps its stored times here.
            match counted.as_deref_mut() {
                Some(c) if skip_until.is_some() => c.keep(&mut packet),
                Some(c) => c.count(&mut packet),
                None => {}
            }
            each(packet)?
        };
        stopped = flow.is_break();
        Ok(flow)
    });
    if stopped {
        return Ok(());
    }
    // A file cut short still gives the frames held back, and then says it was cut.
    if mkv.cut_short(source, &ended).is_none() {
        ended.clone()?;
    }
    let mut ready: Vec<_> = order.finish().into_iter().flat_map(timed).collect();
    ready.extend(decode.finish());
    if send_ready(&mut ready, each)?.is_break() {
        return Ok(());
    }
    ended
}

/// Hands on video frames whose decode times are known.
fn send_ready(
    ready: &mut Vec<(i64, (Packet, Vec<u8>))>,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<()>, Error> {
    for (dts, (mut packet, data)) in ready.drain(..) {
        packet.dts = dts;
        packet.data = data;
        if each(packet)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}
