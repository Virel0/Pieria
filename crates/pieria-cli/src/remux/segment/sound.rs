//! Where the converted track's sound starts and ends around a cut, so that a picture running
//! before or past it plays on in silence. A length the file gives can be wrong, so sound is
//! only called over where the file's packets stop too.

use pieria_core::Source;
use pieria_probe::Stream;
use pieria_remux::{Frame, Role, audio_clock, each_audio_packet};

use super::*;

const SECOND: i64 = 1_000_000_000;
/// The room for a wrong length, as for a short tail at the end of the file.
const SLACK: i64 = SECOND / 4;
/// How much further than its audio a file may store its video.
const INTERLEAVE: i64 = SECOND;

/// A track's sound around a cut, in nanoseconds on the file's timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Sound {
    /// Where its first packet starts; 0 where nothing says.
    pub(super) start: i64,
    /// Where its last packet starts, or 0 where no packet comes with the cut's pictures: only
    /// given where the sound ends before the cut does.
    pub(super) last: Option<i64>,
}

/// The AAC of stream `index` for the cut `request` asks for, on the video's timeline.
pub(super) fn convert(
    source: &(impl Source + Sync),
    file: &File<'_>,
    tracks: &Tracks,
    report: &Report,
    index: usize,
    request: &Request,
    limits: &Limits,
) -> Result<Vec<Frame>, Error> {
    // An unrelated track can continue for minutes past the selected movie.
    // Finish this preview on the video timeline when its duration is known.
    let video = report.streams.get(request.video);
    let end = match video.and_then(|v| v.duration_ns) {
        Some(length) => Some(video_end(file, tracks.video, length)?),
        None => report.duration_ns,
    };
    let selected = report.streams.get(index).ok_or_else(invalid)?;
    let around = |to| {
        let cut = (request.start, to);
        around(source, file, tracks, selected, cut, limits)
    };
    surround::render(source, index, selected, limits, request, end, around)
}

// Where the video track ends on the file's timeline. MP4 gives how long a track plays, which
// starts after its leading empty edits; Matroska's tag already says where it ends.
fn video_end(file: &File<'_>, video: u64, length: u64) -> Result<u64, Error> {
    let File::Mp4(movie) = file else {
        return Ok(length);
    };
    let late: u64 = movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == video)
        .ok_or_else(invalid)?
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .fold(0, |ticks, e| ticks.saturating_add(e.duration));
    let ns = u128::from(late) * 1_000_000_000 / u128::from(movie.timescale.max(1));
    Ok(length.saturating_add(u64::try_from(ns).map_err(|_| invalid())?))
}

fn to_ns(time: i64, timescale: u32) -> i64 {
    let ns = i128::from(time) * i128::from(SECOND) / i128::from(timescale.max(1));
    ns.clamp(i64::MIN.into(), i64::MAX.into()) as i64
}

/// The sound of `stream` around a cut from the keyframe `from`, if it isn't the file's start,
/// that needs sound up to `to`.
fn around(
    source: &impl Source,
    file: &File<'_>,
    tracks: &Tracks,
    stream: &Stream,
    (from, to): (Option<i64>, i64),
    limits: &Limits,
) -> Result<Sound, Error> {
    let clock = audio_clock(file, stream.id)?.timescale;
    let mut first = None;
    each_audio_packet(source, file, stream.id, limits, |packet| {
        first = Some(to_ns(packet.pts, clock).max(0));
        Ok(ControlFlow::Break(()))
    })?;
    let start = first.unwrap_or(0);
    let mut sound = Sound { start, last: None };
    let nanos = |ns: u64| i64::try_from(ns).unwrap_or(i64::MAX);
    let Some(lasts) = stream.duration_ns.map(nanos) else {
        return Ok(sound);
    };
    // MP4 gives how long the sound lasts. Matroska's tag may be that, or its end.
    let end = match file {
        File::Matroska(_) => lasts,
        _ => start.saturating_add(lasts),
    };
    if start >= to || end >= to {
        return Ok(sound);
    }
    let heard = last_packet(source, file, tracks, stream.id, (from, to), limits)?;
    let missing = |at: i64| at.saturating_add(SLACK) < end;
    sound.last = match heard {
        Heard::Throughout => None,
        Heard::Until(at) => (!missing(at)).then_some(at),
        Heard::Nothing => (!missing(from.unwrap_or(0))).then_some(0),
    };
    Ok(sound)
}

enum Heard {
    Throughout,
    Until(i64),
    Nothing,
}

/// The last packet of `audio` stored with the pictures of the cut.
fn last_packet(
    source: &impl Source,
    file: &File<'_>,
    tracks: &Tracks,
    audio: u64,
    (from, to): (Option<i64>, i64),
    limits: &Limits,
) -> Result<Heard, Error> {
    let both = Tracks {
        audio: Some(audio),
        audio_samples: None,
        ..*tracks
    };
    let (video, sound) = pieria_remux::clocks(file, &both)?;
    let sound = sound.unwrap_or(video);
    let start = from
        .map(|ns| {
            let at = checked_ticks(ns, video.timescale).ok_or_else(invalid)?;
            start_at(source, file, tracks.video, at, limits)
        })
        .transpose()?;
    let mut heard = Heard::Nothing;
    let mut packets = MAX_PACKETS;
    let ended = each_packet(source, file, &both, start, limits, |packet| {
        packets = packets.checked_sub(1).ok_or(Error::TooLarge {
            at: 0,
            limit: Limit::Elements,
        })?;
        Ok(match packet.role {
            Role::Audio => {
                let at = to_ns(packet.dts, sound.timescale);
                heard = if at >= to {
                    Heard::Throughout
                } else {
                    Heard::Until(at)
                };
                if at >= to {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            }
            Role::Video if to_ns(packet.dts, video.timescale) > to.saturating_add(INTERLEAVE) => {
                ControlFlow::Break(())
            }
            Role::Video => ControlFlow::Continue(()),
        })
    });
    Cut::default().ends(source, file, ended, limits)?;
    Ok(heard)
}

#[cfg(test)]
mod tests;
