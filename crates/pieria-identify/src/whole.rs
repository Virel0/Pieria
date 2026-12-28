//! Whether a media file is all there: its size against what its headers say, and where each
//! stream's packets end against how long it says it plays.

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Details, Report};

use crate::frames::{Step, Units, walk};
use crate::part::read;
use crate::report::{Depth, StreamEnd, Whole};

mod audio;
mod indexed;
mod matroska;

/// How much of the end is read where nothing says where the last packets are.
const TAIL: u64 = 1024 * 1024;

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

/// Whether the file in `source`, which the probe describes as `report`, is all there.
pub(crate) fn whole<S: Source + ?Sized>(
    source: &S,
    report: &Report,
    depth: Depth,
    limits: &Limits,
) -> Result<Whole, Error> {
    let found = match &report.container {
        Container::Matroska | Container::WebM => matroska::whole(source, depth, limits)?,
        Container::Mp4 | Container::QuickTime => indexed::mp4(source, limits)?,
        Container::Avi => indexed::avi(source, limits)?,
        Container::Wave | Container::Aiff => audio::riff(source)?,
        Container::Flac => audio::flac(source, limits)?,
        Container::WavPack => audio::wavpack(source)?,
        Container::Mp3 => audio::mpeg(source, depth)?,
        Container::MpegTs => transport(source, report, limits)?,
        container => framed(source, container, report)?,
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
    Ok(Whole {
        cut_short: found.cut_short,
        expected_size: found.expected_size,
        duration_ns: found.duration_ns,
        duration_fits,
        streams,
    })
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

/// The ends of a file's streams that share a clock, from where each starts and how long the
/// probe found it to last.
fn clocked(report: &Report) -> Vec<(usize, u64)> {
    let ends = report.streams.iter();
    ends.filter_map(|s| Some((s.index, s.duration_ns?)))
        .collect()
}

/// A transport stream: cut short where its last packet is.
fn transport<S: Source + ?Sized>(
    source: &S,
    report: &Report,
    limits: &Limits,
) -> Result<Found, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let units = Units::Transport {
        len: usize::try_from(ts.packet_size).unwrap_or(188),
        sync: usize::try_from(ts.prefix).unwrap_or(0),
    };
    Ok(Found {
        cut_short: last(source, units)?.1,
        ends: clocked(report),
        ..Found::default()
    })
}

/// A file of units that says nothing of its own length.
fn framed<S: Source + ?Sized>(
    source: &S,
    container: &Container,
    report: &Report,
) -> Result<Found, Error> {
    let Some(units) = Units::of(container) else {
        return Ok(Found::default());
    };
    let (at, mut cut_short) = last(source, units)?;
    if matches!(units, Units::Ogg)
        && cut_short.is_none()
        && let Some(at) = at
    {
        // The last page of a stream says it is; writers that stopped early, and some others,
        // leave that out.
        let page = read(source, at, pieria_ogg::MAX_PAGE_LEN)?;
        let ends = pieria_ogg::parse_page(&page).is_ok_and(|p| p.last);
        cut_short = ends.then_some(false);
    }
    Ok(Found {
        cut_short,
        ends: clocked(report),
        ..Found::default()
    })
}

/// Where the last whole unit near the file's end starts, and `true` where the file ends inside
/// the one after it.
fn last<S: Source + ?Sized>(
    source: &S,
    units: Units,
) -> Result<(Option<u64>, Option<bool>), Error> {
    let from = source.size().unwrap_or(0).saturating_sub(TAIL);
    let (mut last, mut cut) = (None, None);
    walk(source, units, from, |step| match step {
        Step::Unit { at, .. } => last = Some(at),
        Step::Cut { .. } if last.is_some() => cut = Some(true),
        _ => {}
    })?;
    Ok((last, cut))
}

#[cfg(test)]
mod tests;
