//! Files of units after one another: whether the last is whole, and what lies between them and
//! after them. All of a small file is stepped through, and of a larger one its start and its end.

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Report};

use super::Found;
use crate::frames::{Step, Units, walk};
use crate::part::read;
use crate::report::{Depth, Place};
use crate::stray::{Stray, tags_end};

/// How much of the start and of the end is stepped through where not everything is read.
const WINDOW: u64 = 1024 * 1024;

/// How much is stepped through to tell whether units are at some place.
const PIECE: u64 = 256 * 1024;

/// What a file's units are found to be.
#[derive(Default)]
pub(super) struct Walked {
    /// Where the last whole one starts.
    pub(super) last: Option<u64>,
    /// How many there are, where all were stepped through.
    pub(super) count: Option<u64>,
    /// `true` where the file ends inside one, else `None`: the end of a whole one tells nothing.
    pub(super) cut: Option<bool>,
}

/// Steps through the units of `source` from byte `from`, and gives `stray` what else there is.
pub(super) fn units<S: Source + ?Sized>(
    source: &S,
    units: Units,
    from: u64,
    depth: Depth,
    stray: &mut Stray<'_, S>,
) -> Result<Walked, Error> {
    let size = source.size().unwrap_or(0);
    if depth == Depth::Everything || size.saturating_sub(from) <= 2 * WINDOW {
        let (mut walked, count) = stretch(source, units, from, size, true, stray)?;
        walked.count = Some(count);
        return Ok(walked);
    }
    let head = from.saturating_add(WINDOW);
    stretch(source, units, from, head, true, stray)?;
    let tail = size - WINDOW;
    if there(source, units, tail, size)? {
        return Ok(stretch(source, units, tail, size, false, stray)?.0);
    }
    // None near the end: they stop somewhere before it. Halve to the piece they stop in.
    let (mut low, mut high) = (0u64, (tail - from).div_ceil(PIECE));
    while low.saturating_add(1) < high {
        let middle = low.midpoint(high);
        let at = from.saturating_add(middle * PIECE);
        if there(source, units, at, at.saturating_add(PIECE))? {
            low = middle;
        } else {
            high = middle;
        }
    }
    let at = from.saturating_add(low * PIECE);
    let mut end = at;
    walk(
        source,
        units,
        (at, high.saturating_mul(PIECE).saturating_add(from)),
        low == 0,
        |step| {
            if let Step::Unit { end: e, .. } = step {
                end = e;
            }
        },
    )?;
    after(source, end, stray)?;
    Ok(Walked::default())
}

/// Whether units follow one another somewhere from `at` to `to`.
fn there<S: Source + ?Sized>(source: &S, units: Units, at: u64, to: u64) -> Result<bool, Error> {
    let mut any = false;
    walk(source, units, (at, to), false, |step| {
        any |= matches!(step, Step::Unit { .. });
    })?;
    Ok(any)
}

/// Steps through the units from `from` to `to`, and says how many there are.
fn stretch<S: Source + ?Sized>(
    source: &S,
    units: Units,
    from: u64,
    to: u64,
    aligned: bool,
    stray: &mut Stray<'_, S>,
) -> Result<(Walked, u64), Error> {
    let size = source.size().unwrap_or(0);
    let mut walked = Walked::default();
    let (mut count, mut failed) = (0u64, None);
    walk(source, units, (from, to), aligned, |step| match step {
        Step::Unit { at, .. } => {
            walked.last = Some(at);
            count = count.saturating_add(1);
        }
        Step::Cut { .. } => walked.cut = walked.last.map(|_| true),
        Step::Lost { at, end } if failed.is_none() => {
            let noted = if end == size {
                after(source, at, stray)
            } else {
                stray.block(Place::Between, at, end)
            };
            failed = noted.err();
        }
        Step::Lost { .. } => {}
    })?;
    failed.map_or(Ok((walked, count)), Err)
}

/// Notes what follows the last unit, which ends at `at`, past a music file's tags.
pub(super) fn after<S: Source + ?Sized>(
    source: &S,
    at: u64,
    stray: &mut Stray<'_, S>,
) -> Result<(), Error> {
    let at = tags_end(source, at)?;
    stray.block(Place::After, at, source.size().unwrap_or(0))
}

/// A transport stream.
pub(super) fn transport<S: Source + ?Sized>(
    source: &S,
    report: &Report,
    depth: Depth,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let packets = Units::Transport {
        len: usize::try_from(ts.packet_size).unwrap_or(188),
        sync: usize::try_from(ts.prefix).unwrap_or(0),
    };
    Ok(Found {
        cut_short: units(source, packets, 0, depth, stray)?.cut,
        ends: clocked(report),
        ..Found::default()
    })
}

/// A file of another container's units, none of which says how many there are.
pub(super) fn framed<S: Source + ?Sized>(
    source: &S,
    container: &Container,
    report: &Report,
    depth: Depth,
    stray: &mut Stray<'_, S>,
) -> Result<Option<Found>, Error> {
    let Some(kind) = Units::of(container) else {
        return Ok(None);
    };
    let start = pieria_probe::id3_end(&read(source, 0, 10)?).unwrap_or(0);
    let walked = units(source, kind, start, depth, stray)?;
    let mut cut_short = walked.cut;
    if matches!(kind, Units::Ogg)
        && cut_short.is_none()
        && let Some(at) = walked.last
    {
        // The last page of a stream says it is; writers that stopped early, and some others,
        // leave that out.
        let page = read(source, at, pieria_ogg::MAX_PAGE_LEN)?;
        let ends = pieria_ogg::parse_page(&page).is_ok_and(|p| p.last);
        cut_short = ends.then_some(false);
    }
    Ok(Some(Found {
        cut_short,
        ends: clocked(report),
        ..Found::default()
    }))
}

/// The ends of a file's streams that share a clock, from where each starts and how long the
/// probe found it to last.
fn clocked(report: &Report) -> Vec<(usize, u64)> {
    let ends = report.streams.iter();
    ends.filter_map(|s| Some((s.index, s.duration_ns?)))
        .collect()
}
