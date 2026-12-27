//! Only accept edits that show the complete timed text track once, at normal speed.
//! A leading empty edit is in movie ticks. The samples are in media ticks.
use pieria_core::Error;
use pieria_mp4::{Movie, Track, TrackSample};

const UNSUPPORTED: Error = Error::Unsupported {
    at: 0,
    what: "MP4 timed text on the movie timeline",
};

pub(super) fn delay(movie: &Movie, track: &Track) -> Result<i64, Error> {
    if movie.fragmented
        || movie.timescale == 0
        || track.timescale == 0
        || track.media_duration == 0
        || track.entries.len() != 1
        || movie.tracks.iter().filter(|t| t.id == track.id).count() != 1
        || track.edits.iter().any(|e| e.rate != 0x10000)
    {
        return Err(UNSUPPORTED);
    }
    let (gap, play) = match track.edits.as_slice() {
        [] => return Ok(0),
        [play] => (0, play),
        [gap, play] if gap.media_time.is_none() => (gap.duration, play),
        _ => return Err(UNSUPPORTED),
    };
    if play.media_time != Some(0)
        || u128::from(play.duration) * u128::from(track.timescale)
            < u128::from(track.media_duration) * u128::from(movie.timescale)
    {
        return Err(UNSUPPORTED);
    }
    i64::try_from(u128::from(gap) * 1_000_000_000 / u128::from(movie.timescale))
        .map_err(|_| UNSUPPORTED)
}

/// Reject truncated or styled cues and clock overflow instead of silently losing a line.
pub(super) fn shift(s: &TrackSample, track: &Track, at: i64, delay: i64) -> Result<i64, Error> {
    let (&length, text) = s.data.split_first_chunk::<2>().ok_or(UNSUPPORTED)?;
    let end = u64::try_from(s.sample.presentation_time)
        .ok()
        .and_then(|n| n.checked_add(u64::from(s.duration)))
        .ok_or(UNSUPPORTED)?;
    if end > track.media_duration
        || usize::from(u16::from_be_bytes(length)) != text.len()
        || text.contains(&0)
        || std::str::from_utf8(text).is_err()
        || (!text.is_empty() && s.duration == 0)
    {
        return Err(UNSUPPORTED);
    }
    let end_ns = u128::from(end) * 1_000_000_000 / u128::from(track.timescale);
    i64::try_from(end_ns)
        .ok()
        .and_then(|ns| ns.checked_add(delay))
        .ok_or(UNSUPPORTED)?;
    at.checked_add(delay).ok_or(UNSUPPORTED)
}
