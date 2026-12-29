//! Whether a media file is all there: its size against what its headers say, and where each
//! stream's packets end against how long it says it plays. The same steps through a file find what
//! in it belongs to nothing.

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Details, Report};

use crate::report::{Depth, StreamEnd, Whole};
use crate::stray::Stray;

mod asf;
mod audio;
mod chunks;
mod framed;
mod indexed;
mod listed;
mod matroska;

/// What a container's own check finds.
#[derive(Default)]
struct Found {
    cut_short: Option<bool>,
    expected_size: Option<u64>,
    /// How long its headers say it plays, in nanoseconds.
    duration_ns: Option<u64>,
    /// Where streams end in nanoseconds, by their place in the report.
    ends: Vec<(usize, u64)>,
    /// Streams known to have packets near the end, or none there, whose last wasn't found.
    near_end: Vec<(usize, bool)>,
    /// Whether some track's end wasn't found, so that it may be past the others.
    open: bool,
}

/// Whether the file in `source`, which the probe describes as `report`, is all there; `None` for a
/// container that isn't looked into. What nothing in the file accounts for goes to `stray`.
pub(crate) fn whole<S: Source + ?Sized>(
    source: &S,
    report: &Report,
    depth: Depth,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Option<Whole>, Error> {
    let found = match &report.container {
        Container::Matroska | Container::WebM => matroska::whole(source, depth, limits, stray)?,
        Container::Mp4 | Container::QuickTime => indexed::mp4(source, limits, stray)?,
        Container::Avi => indexed::avi(source, limits, stray)?,
        Container::Asf => asf::whole(source, depth, limits, stray)?,
        Container::Wave | Container::Aiff => audio::riff(source, limits, stray)?,
        Container::Flac => audio::flac(source, limits, stray)?,
        Container::WavPack => audio::wavpack(source, depth, stray)?,
        Container::Ape => audio::ape(source, limits, stray)?,
        Container::Musepack => audio::musepack(source, depth, limits, stray)?,
        Container::Mp3 => audio::mpeg(source, depth, stray)?,
        Container::MpegTs => framed::transport(source, report, depth, limits, stray)?,
        container => match framed::framed(source, container, report, depth, stray)? {
            Some(found) => found,
            None => return Ok(None),
        },
    };
    let mut streams: Vec<StreamEnd> = report
        .streams
        .iter()
        .filter(|s| matches!(s.details, Details::Video(_) | Details::Audio(_)))
        .map(|s| StreamEnd {
            index: s.index,
            end_ns: found.ends.iter().find(|e| e.0 == s.index).map(|e| e.1),
            reaches_end: found.near_end.iter().find(|e| e.0 == s.index).map(|e| e.1),
        })
        .collect();
    let longest = streams.iter().filter_map(|s| s.end_ns).max();
    // A header's length takes in subtitles, which may run on past the picture.
    let held = found.ends.iter().map(|e| e.1).max();
    if let Some(total) = found.duration_ns.or(longest) {
        for s in &mut streams {
            let reaches = |end: u64| end.saturating_add(tolerance(total)) >= total;
            s.reaches_end = s.end_ns.map(reaches).or(s.reaches_end);
        }
    }
    let fits = |total: u64, held: u64| total.abs_diff(held) <= tolerance(total);
    let duration_fits = found
        .duration_ns
        .zip(held)
        .map(|(total, held)| fits(total, held))
        .filter(|fits| *fits || !found.open);
    Ok(Some(Whole {
        cut_short: found.cut_short,
        expected_size: found.expected_size,
        duration_ns: found.duration_ns,
        duration_fits,
        streams,
    }))
}

/// How far from a file's end, in nanoseconds, a stream may stop and still be said to reach it:
/// sound often stops some seconds before the picture.
fn tolerance(total: u64) -> u64 {
    const SECOND: u64 = 1_000_000_000;
    (total / 50).clamp(2 * SECOND, 60 * SECOND)
}

/// `count` units of `rate` a second in nanoseconds.
fn ns(count: u64, rate: u64) -> Option<u64> {
    let ns = u128::from(count) * 1_000_000_000;
    u64::try_from(ns.checked_div(u128::from(rate))?).ok()
}

#[cfg(test)]
mod tests;
