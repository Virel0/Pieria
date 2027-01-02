//! Hearing every audio track at the same places.

use std::cell::Cell;
use std::ops::ControlFlow;

use pieria_audio::{Audio, Decoded};
use pieria_core::{Error, Limits, Source};

use crate::bounded::{Bounded, Stop};
use crate::passage::{Heard, Take};
use crate::places::{Place, Places, Stretch, Unreached, Way};
use crate::report::Reason;

/// How much later than its cluster the first sound may start: a muxer may put a track's blocks a
/// while behind another's.
const LATE_MS: u64 = 1000;

/// A track, and what was heard of it.
pub(crate) struct Track {
    /// Its place among the file's streams.
    pub(crate) stream: usize,
    /// What was heard at each place, in the order of [`Places`], or why nothing was.
    pub(crate) passages: Vec<Result<Heard, Reason>>,
    pub(crate) harm: Harm,
}

/// What went wrong in hearing a track.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Harm {
    /// Times frames after one that decoded didn't.
    pub(crate) breaks: u64,
    /// Frames that decoded with part of their sound damaged.
    pub(crate) partly: u64,
    /// Why there may be more to hear than was, other than at the places: the limit that ended a
    /// passage before its time, or what the file lacks.
    pub(crate) cut: Option<Reason>,
    /// Places whose sound was there and didn't decode at all.
    pub(crate) undecodable: u64,
}

/// A failure of the source itself, which ends the check.
pub(crate) fn source_failed(stop: Option<Stop>, e: Error) -> Result<Reason, Error> {
    match stop {
        Some(Stop::Bytes) => Ok(Reason::Bytes),
        Some(Stop::Time) => Ok(Reason::Time),
        Some(Stop::Source(..)) => Err(e),
        None => Ok(match e {
            Error::Unsupported { .. } => Reason::Codec,
            _ => Reason::Damaged,
        }),
    }
}

/// Hears `streams` at each of `places`, place by place, so that should the bytes or the time run
/// out every track has been heard at the same ones. `after` is called with each place once its
/// tracks were, for what else lies there and is read by now.
pub(crate) fn listen<S: Source + Sync + ?Sized>(
    source: &Bounded<'_, S>,
    streams: &[usize],
    places: &Places<'_>,
    limits: &Limits,
    mut after: impl FnMut(&Place) -> Result<(), Error>,
) -> Result<Vec<Track>, Error> {
    let mut tracks: Vec<Track> = streams
        .iter()
        .map(|&stream| Track {
            stream,
            passages: Vec::new(),
            harm: Harm {
                cut: places.lacks,
                ..Harm::default()
            },
        })
        .collect();
    let mut taken = Vec::new();
    for index in 0..places.count() {
        let share = source.left() / (places.count() - index) as u64;
        source.allow(share);
        let before = source.count().0;
        let left = || share.saturating_sub(source.count().0 - before);
        let place = match places.way(source, index, &taken, share / 4 * 3, limits) {
            Ok(Ok(place)) => {
                taken.push(place.way);
                Ok(place)
            }
            Ok(Err(Unreached::Repeated)) => continue,
            Ok(Err(Unreached::NoIndex)) => Err(places.lost.unwrap_or(Reason::NoIndex)),
            Ok(Err(Unreached::Missing)) => Err(Reason::Missing),
            Err(e) => Err(source_failed(source.stopped(), e)?),
        };
        // Where the passage starts: the same for every track, set by the first that sounds.
        let from = Cell::new(None);
        for track in &mut tracks {
            // A stretch that lacks what names its streams says so too: the next may not.
            let stretch = matches!(place, Ok(place) if matches!(place.way, Way::Stretch(..)));
            let gone = !stretch && track.passages.iter().any(|p| is(p, Reason::Codec));
            let heard = match place {
                _ if gone => Err(Reason::Codec),
                Err(reason) => Err(reason),
                Ok(place) => {
                    // A track with nothing here would be looked for to the end of the file.
                    source.allow(left() / 4 * 3);
                    let before = track.harm;
                    let mut place = place;
                    let mut heard = hear(source, track, &place, places, &from, limits)?;
                    // Whether its sound goes on is told by what comes after.
                    for last in [false, true] {
                        let longer = heard.as_ref().ok().and_then(|h| longer(&place, h, last));
                        let Some(way) = longer else {
                            break;
                        };
                        place.way = way;
                        track.harm = before;
                        heard = hear(source, track, &place, places, &from, limits)?;
                    }
                    heard
                }
            };
            track.passages.push(heard);
        }
        if let Ok(place) = place {
            source.allow(left());
            after(&place)?;
        }
    }
    for track in &mut tracks {
        // A codec that decodes at one place isn't what keeps another from being heard.
        if track.passages.iter().any(Result::is_ok) {
            for passage in &mut track.passages {
                if is(passage, Reason::Codec) {
                    *passage = Err(Reason::Damaged);
                }
            }
        }
    }
    Ok(tracks)
}

/// The stretch to read instead if the one `place` has ended before `heard`'s passage did: by the
/// rate so far as long as it takes, or the `last` time and if that is hardly longer, all there
/// may be.
fn longer(place: &Place, heard: &Heard, last: bool) -> Option<Way> {
    let Way::Stretch(at, len, most) = place.way else {
        return None;
    };
    if len >= most || !heard.cover.open() {
        return None;
    }
    let came = heard.sounds_ms.saturating_sub(heard.from_ms) + heard.length_ms + place.settle_ms;
    let wanted = place.length_ms + 2 * place.settle_ms;
    let enough = u128::from(len) * u128::from(wanted) / u128::from(came.max(1));
    let enough = u64::try_from(enough).unwrap_or(u64::MAX);
    let enough = if !last && enough / 8 * 7 > len {
        enough
    } else {
        most
    };
    Some(Way::Stretch(at, enough.min(most), most))
}

fn is(passage: &Result<Heard, Reason>, reason: Reason) -> bool {
    matches!(passage, Err(r) if *r == reason)
}

/// The breaks of a track that are its own: a stretch that `ran_out` ends wherever it does, in the
/// middle of a frame too, which then is the last thing in it.
fn breaks(decoded: &Decoded, ran_out: bool) -> u64 {
    let cut = u64::from(ran_out && decoded.ends_broken);
    decoded.breaks.saturating_sub(cut)
}

/// Decodes one track from where `place` is, `each` block until it has enough.
fn decode<S: Source + Sync + ?Sized>(
    source: &Bounded<'_, S>,
    stream: usize,
    place: &Place,
    places: &Places<'_>,
    limits: &Limits,
    each: impl FnMut(&Audio<'_>, &[u32], i64) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    match place.way {
        Way::Cluster(at) => pieria_audio::each_block_at_cluster(source, stream, limits, at, each),
        Way::Stretch(at, len, _) => {
            let stretch = Stretch::new(source, at, len);
            pieria_audio::each_block_placed(&stretch, stream, limits, 0, each)
        }
        Way::Time(ms) => {
            let ns = ms.saturating_mul(1_000_000);
            if places.packets() {
                pieria_audio::each_block_placed(source, stream, limits, ns, each)
            } else {
                pieria_audio::each_block_from(source, Some(stream), limits, ns, |_| {}, each)
            }
        }
        Way::Start => pieria_audio::each_block_from(source, Some(stream), limits, 0, |_| {}, each),
    }
}

/// Hears one track at one place.
fn hear<S: Source + Sync + ?Sized>(
    source: &Bounded<'_, S>,
    track: &mut Track,
    place: &Place,
    places: &Places<'_>,
    from: &Cell<Option<u64>>,
    limits: &Limits,
) -> Result<Result<Heard, Reason>, Error> {
    let clock = &places.clock;
    let mut take: Option<Take> = None;
    let mut full = false;
    let mut each = |audio: &Audio<'_>, speakers: &[u32], at: i64| {
        if matches!(source.stopped(), Some(Stop::Time)) {
            return Ok(ControlFlow::Break(()));
        }
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        let at = clock.onward(at, rate, from.get().unwrap_or(0));
        let take = match &mut take {
            Some(take) => take,
            None => {
                let at_ms = at.max(0).unsigned_abs().saturating_mul(1000) / u64::from(rate.max(1));
                let cluster = clock.at(place.at_ms);
                let start = from.get().unwrap_or(match place.way {
                    Way::Time(ms) => ms,
                    // Sound that starts long after its cluster does is missing from there.
                    Way::Cluster(_) if at_ms > cluster.saturating_add(LATE_MS) => {
                        cluster.saturating_add(place.settle_ms)
                    }
                    _ => at_ms.saturating_add(place.settle_ms),
                });
                from.set(Some(start));
                take.insert(Take::new(start, place.length_ms))
            }
        };
        let flow = take.push(audio, speakers, at)?;
        full |= flow.is_break();
        Ok(flow)
    };
    let decoded = decode(source, track.stream, place, places, limits, &mut each);
    let stop = source.stopped();
    let missed = match decoded {
        Ok(decoded) => {
            let ran_out = !full && matches!(place.way, Way::Stretch(..));
            track.harm.breaks += breaks(&decoded, ran_out);
            track.harm.partly += decoded.damaged;
            match stop {
                Some(Stop::Bytes) => Reason::Bytes,
                Some(Stop::Time) => Reason::Time,
                _ if place.scant => Reason::Bytes,
                _ => Reason::Empty,
            }
        }
        Err(e) => {
            let reason = source_failed(stop, e)?;
            track.harm.undecodable += u64::from(reason == Reason::Damaged);
            reason
        }
    };
    if !full && matches!(missed, Reason::Bytes | Reason::Time) {
        track.harm.cut = Some(missed);
    }
    if matches!(missed, Reason::Codec) {
        return Ok(Err(missed));
    }
    let heard = match take.map(|take| take.heard(limits)).transpose() {
        Ok(heard) => heard.flatten(),
        // Sound that isn't any, such as samples far past full scale.
        Err(_) => {
            track.harm.undecodable += 1;
            return Ok(Err(Reason::Damaged));
        }
    };
    Ok(heard.ok_or(missed).map(|mut heard| {
        let (since, left) = (clock.since(heard.from_ms), clock.left(heard.from_ms));
        heard.unheard = heard.cover.unheard(since, left).then_some(missed);
        heard
    }))
}

#[cfg(test)]
mod tests;
