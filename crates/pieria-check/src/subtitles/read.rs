//! Reading lines: a few by the index, all of a small file's, or those at one place.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::Matroska;
use pieria_probe::Codec;
use pieria_subs::styles::{Style, styles};
use pieria_subs::{Block, Event};

use super::{Entry, From, MOST_LINES, Track, enough, ms};
use crate::bounded::Bounded;
use crate::report::{Counted, Reason};

/// How many minutes lines are read from, and how many in each: more where a line may be a sign.
const PLACING: (usize, usize) = (32, 3);
const PLAIN: (usize, usize) = (16, 1);

/// What the lines read look like.
#[derive(Debug, Clone, Default)]
pub(super) struct Look {
    pub(super) read: u64,
    pub(super) placed: u64,
    pub(super) blank: u64,
    pub(super) minutes: u64,
    pub(super) minutes_plain: u64,
}

/// Up to `most` of `0..len`, evenly spread.
fn spread(len: usize, most: usize) -> impl Iterator<Item = usize> {
    let count = len.min(most);
    (0..count).map(move |i| (2 * i + 1) * len / (2 * count))
}

/// Reads a few of `track`'s lines, from minutes spread over the film and at different times in
/// each: one sign is often many lines at once.
pub(super) fn read<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    track: &mut Track,
    limits: &Limits,
) -> Result<(), Error> {
    let Some(own) = mkv.tracks.iter().find(|t| t.number == track.id) else {
        return Ok(());
    };
    let parse = |data: &[u8]| {
        let block = Block {
            start_ns: 0,
            duration_ns: 1,
            data,
        };
        let blocks = (!data.is_empty()).then_some(block).into_iter();
        pieria_subs::from_matroska(&own.codec_id, &own.codec_private, blocks, limits)
    };
    let script = parse(&[])?.script;
    let styles = script.as_ref().map(styles).unwrap_or_default();
    let (minutes, each) = if matches!(track.codec, Codec::Ass | Codec::Ssa) {
        PLACING
    } else {
        PLAIN
    };
    let with_lines: Vec<std::ops::Range<usize>> = track.minutes().into_values().collect();
    for m in spread(with_lines.len(), minutes) {
        let Some(entries) = with_lines.get(m).and_then(|r| track.entries.get(r.clone())) else {
            continue;
        };
        let mut moments: Vec<&Entry> = entries.iter().collect();
        moments.dedup_by_key(|e| e.at_ms);
        let (mut any, mut plain) = (false, false);
        for entry in spread(moments.len(), each).filter_map(|i| moments.get(i)) {
            let data = match &entry.from {
                From::Cue(cue) => pieria_mkv::cued_frame(source, mkv, cue, limits)?.map(|f| f.data),
                From::Data(data) => Some(data.clone()),
                From::Nowhere => None,
            };
            let Some(Ok(lines)) = data.map(|d| parse(&d)) else {
                continue;
            };
            for event in &lines.events {
                any = true;
                track.look.read += 1;
                match shown(event, &styles) {
                    Shown::Blank => track.look.blank += 1,
                    Shown::Placed => track.look.placed += 1,
                    Shown::Plain => plain = true,
                }
            }
        }
        track.look.minutes += u64::from(any);
        track.look.minutes_plain += u64::from(plain);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// Nothing.
    Blank,
    /// Somewhere on the picture, drawn, or timed by the syllable.
    Placed,
    /// Text at the picture's foot.
    Plain,
}

/// How a line is shown, by its markup and its style.
fn shown(event: &Event, styles: &[Style]) -> Shown {
    let mut text = String::new();
    let mut tags: Vec<&str> = Vec::new();
    let mut rest = event.text.as_str();
    while let Some((before, after)) = rest.split_once('{') {
        let Some((block, next)) = after.split_once('}') else {
            break;
        };
        text.push_str(before);
        tags.extend(block.split('\\').skip(1));
        rest = next;
    }
    text.push_str(rest);
    let text = text
        .replace("\\N", " ")
        .replace("\\n", " ")
        .replace("\\h", " ");
    if text.trim().is_empty() {
        return Shown::Blank;
    }
    let number = |tag: &str, name: &str| -> Option<u32> { tag.strip_prefix(name)?.parse().ok() };
    let style = styles.iter().find(|s| s.name == event.style);
    // A numeric keypad's lowest row is the foot.
    let mut foot = style.is_none_or(|s| (1..=3).contains(&s.alignment));
    for tag in &tags {
        if let Some(an) = number(tag, "an") {
            foot = (1..=3).contains(&an);
        } else if let Some(a) = number(tag, "a") {
            // SSA's own numbers: 4 more at the top, 8 more in the middle.
            foot = (1..=3).contains(&a);
        }
    }
    let puts = |tag: &&str| {
        ["pos(", "move(", "org(", "clip(", "iclip("]
            .iter()
            .any(|name| tag.starts_with(name))
            || ["k", "K", "kf", "ko"]
                .iter()
                .any(|k| number(tag, k).is_some())
            || number(tag, "p").is_some_and(|p| p > 0)
    };
    if !foot || tags.iter().any(puts) || !event.effect.trim().is_empty() {
        Shown::Placed
    } else {
        Shown::Plain
    }
}

/// Counts every line of a small file, keeping the text of those that are text, and says why it
/// stopped if there were too many. Of a file that can't be read through, those before that are
/// counted for the tracks without any.
pub(super) fn walk<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    tracks: &mut [Track],
    at_ms: impl Fn(u64) -> u64,
    limits: &Limits,
) -> Result<Option<Reason>, Error> {
    let numbers: Vec<u64> = tracks.iter().map(|t| t.id).collect();
    let mut found: BTreeMap<u64, Vec<Entry>> = BTreeMap::new();
    let (mut count, mut bytes) = (0usize, 0u64);
    let read = pieria_mkv::each_frame(source, mkv, &numbers, None, limits, |frame| {
        let own = tracks.iter().find(|t| t.id == frame.track);
        let data = if own.is_some_and(Track::text) {
            frame.data
        } else {
            Vec::new()
        };
        if count >= MOST_LINES {
            return Ok(ControlFlow::Break(()));
        }
        count += 1;
        bytes = bytes.saturating_add(data.len() as u64);
        limits.allocation(bytes, 0)?;
        found.entry(frame.track).or_default().push(Entry {
            at_ms: at_ms(u64::try_from(frame.timestamp).unwrap_or(0)),
            from: From::Data(data),
        });
        Ok(ControlFlow::Continue(()))
    });
    let many = (count >= MOST_LINES).then_some(Reason::TooMany);
    let whole = read.is_ok() && many.is_none();
    for track in tracks.iter_mut() {
        if whole || track.entries.is_empty() {
            track.fill(found.remove(&track.id).unwrap_or_default().into_iter());
            track.counted = Counted::Whole;
        }
    }
    read.map(|()| many)
}

/// Counts the lines from a cluster on, for as long as a passage lasts.
pub(super) fn from_cluster<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    at: u64,
    length_ms: u64,
    start_ns: i64,
    tracks: &mut [Track],
    limits: &Limits,
) -> Result<(), Error> {
    let mut wanted: Vec<u64> = missing(tracks).map(|t| t.id).collect();
    if wanted.is_empty() {
        return Ok(());
    }
    // Every track's blocks, so that one of another ends the walk in time.
    let uncounted = wanted.clone();
    wanted = mkv.tracks.iter().map(|t| t.number).collect();
    let mut from = None;
    pieria_mkv::each_frame(source, mkv, &wanted, Some(at), limits, |frame| {
        let ns = i128::from(frame.timestamp) * i128::from(mkv.info.timestamp_scale);
        let at_ms = ms(ns - i128::from(start_ns));
        if at_ms > from.get_or_insert(at_ms).saturating_add(length_ms) {
            return Ok(ControlFlow::Break(()));
        }
        if uncounted.contains(&frame.track) {
            add(tracks, frame.track, at_ms);
        }
        Ok(ControlFlow::Continue(()))
    })
}

/// Counts the packets in a stretch of a transport stream that starts about `at_ms` into the film.
pub(super) fn from_stretch<S: Source + ?Sized>(
    stretch: &S,
    at_ms: u64,
    tracks: &mut [Track],
    limits: &Limits,
) -> Result<(), Error> {
    let pids: Vec<u16> = missing(tracks)
        .filter_map(|t| u16::try_from(t.id).ok())
        .collect();
    if pids.is_empty() {
        return Ok(());
    }
    let ts = pieria_ts::read(stretch, limits)?;
    pieria_ts::each_payload_of(stretch, &ts, &pids, 0..u64::MAX, limits, |payload, _| {
        add(tracks, u64::from(payload.pid), at_ms);
        Ok(ControlFlow::Continue(()))
    })
}

fn missing(tracks: &[Track]) -> impl Iterator<Item = &Track> {
    tracks.iter().filter(|t| t.counted == Counted::Passages)
}

fn add(tracks: &mut [Track], id: u64, at_ms: u64) {
    if let Some(track) = tracks.iter_mut().find(|t| t.id == id) {
        let place = track.entries.partition_point(|e| e.at_ms <= at_ms);
        let from = From::Nowhere;
        track.entries.insert(place, Entry { at_ms, from });
    }
}

/// The lines that an MP4 track's tables tell of, after `looked` of them in the tracks before; and
/// in `track` why there may be more.
pub(super) fn tabled<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    own: &pieria_mp4::Track,
    track: &mut Track,
    looked: &mut usize,
    at_ms: impl Fn(i128) -> u64,
) -> Vec<Entry> {
    let scale = i128::from(own.timescale.max(1));
    // An entry with no text between two lines is how MP4 says that nothing is shown.
    let empty = match track.codec {
        Codec::MovText => 2,
        Codec::WebVtt => 8,
        _ => 0,
    };
    let mut entries = Vec::new();
    match pieria_mp4::samples(&own.sample_tables) {
        Ok(samples) => {
            for sample in samples {
                track.lost = enough(source, *looked);
                *looked += 1;
                let sample = match sample {
                    _ if track.lost.is_some() => break,
                    Ok(sample) => sample,
                    Err(_) => {
                        track.lost = Some(Reason::Damaged);
                        break;
                    }
                };
                if sample.offset.saturating_add(u64::from(sample.size))
                    > source.size().unwrap_or(u64::MAX)
                {
                    track.lost = Some(Reason::Missing);
                    break;
                }
                let ns = i128::from(sample.presentation_time) * 1_000_000_000 / scale;
                if sample.size > empty {
                    entries.push(Entry {
                        at_ms: at_ms(ns),
                        from: From::Nowhere,
                    });
                }
            }
        }
        Err(_) => track.lost = Some(Reason::Damaged),
    }
    entries
}

#[cfg(test)]
mod tests;
