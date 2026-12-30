//! Where an MP4 track's media sits on the movie's timeline, and what of it is shown: its edit
//! list (Apple's QuickTime File Format, "Edit list atoms"), or for AAC without one, Apple's
//! gapless note as ffmpeg takes it (`docs/observations/m4a-gapless.md`).

use pieria_core::Error;
use pieria_mp4::{Gapless, Movie, TimeRun, Track};
use pieria_probe::Codec;

use crate::input::edit_shift;

/// The QuickTime File Format's normal playback rate, 1.0 in 16.16 fixed point.
const NORMAL_RATE: i32 = 0x1_0000;

/// The least priming in Apple's note that ffmpeg ignores (measured, as `pieria-audio` records).
const PRIMING_LIMIT: u64 = 16_384;

/// Where a track's media sits on the movie's timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Timing {
    /// Ticks added to its media times to put them on the timeline.
    pub shift: i64,
    /// Where the media shown starts, in its ticks: the media before it is a codec's priming,
    /// decoded but not shown.
    pub start: u64,
    /// Where the media shown ends, in its ticks, where the edit list or note says.
    pub end: Option<u64>,
    /// Whether the end is an edit list's, which ffmpeg's copies cut audio at, leaving out the
    /// frames after it; a gapless note's end leaves them in, wholly padding.
    pub edited: bool,
}

/// `track`'s timing, its samples lasting `times` (its tables', or its fragments' where it's
/// fragmented). Anything but empty edits followed by one edit of media at the normal rate
/// would cut or stretch the media, which a copy can't carry, so it's refused; an edit starting
/// past the media's end is left aside.
pub(super) fn timing(
    movie: &Movie,
    track: &Track,
    codec: &Codec,
    times: &[TimeRun],
) -> Result<Timing, Error> {
    let mut media = track.edits.iter().skip_while(|e| e.media_time.is_none());
    match (media.next(), media.next()) {
        // An edit starting where the media has ended would show nothing; ffmpeg's copies leave
        // such a list aside, and so does this.
        (Some(edit), None) if edit.media_time.is_some_and(|t| t >= length(times)) => Ok(Timing {
            shift: 0,
            start: 0,
            end: None,
            edited: false,
        }),
        (Some(edit), None) if edit.rate == NORMAL_RATE => {
            let start = edit.media_time.unwrap_or(0);
            let shown = ticks(edit.duration, track.timescale, movie.timescale);
            // A fragmented movie's edit is written before its length is known: 0 is all there is
            // (`docs/observations/mp4-fragments.md`).
            let known = !(movie.fragmented && edit.duration == 0);
            Ok(Timing {
                shift: edit_shift(movie, track)?,
                start,
                end: known.then_some(start.saturating_add(shown)),
                edited: known,
            })
        }
        (None, _) if track.edits.is_empty() => {
            let note = movie
                .gapless
                .filter(|g| *codec == Codec::Aac && g.track == Some(track.id));
            let total = (!movie.fragmented).then(|| length(times));
            Ok(note.map_or(
                Timing {
                    shift: 0,
                    start: 0,
                    end: None,
                    edited: false,
                },
                |n| noted(n, total),
            ))
        }
        _ => Err(Error::Unsupported {
            at: 0,
            what: "an edit list other than one edit of media after any empty ones",
        }),
    }
}

/// What Apple's note keeps of a track `total` ticks long (unknown in a fragmented movie), as
/// ffmpeg takes it: priming of 16,384 or more is ignored, and so is padding of the whole track
/// or more, or of a track of unknown length; a note that would keep nothing is ignored whole.
fn noted(note: Gapless, total: Option<u64>) -> Timing {
    let priming = Some(u64::from(note.priming))
        .filter(|&p| p < PRIMING_LIMIT)
        .unwrap_or(0);
    let shift = -i64::try_from(priming).unwrap_or(0);
    let Some(total) = total else {
        return Timing {
            shift,
            start: priming,
            end: None,
            edited: false,
        };
    };
    let padding = Some(u64::from(note.padding))
        .filter(|&p| p < total)
        .unwrap_or(0);
    if priming.saturating_add(padding) >= total {
        return Timing {
            shift: 0,
            start: 0,
            end: None,
            edited: false,
        };
    }
    Timing {
        shift,
        start: priming,
        end: Some(total - padding),
        edited: false,
    }
}

/// How long samples lasting `times` last together, in their ticks.
pub(super) fn length(times: &[TimeRun]) -> u64 {
    times
        .iter()
        .map(|r| u64::from(r.count).saturating_mul(u64::from(r.duration)))
        .fold(0, u64::saturating_add)
}

/// `movie_ticks` of the movie's time scale in ticks of the track's, to the nearest.
fn ticks(movie_ticks: u64, track_scale: u32, movie_scale: u32) -> u64 {
    let per = u128::from(movie_scale.max(1));
    let t = (u128::from(movie_ticks) * u128::from(track_scale) + per / 2) / per;
    u64::try_from(t).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
