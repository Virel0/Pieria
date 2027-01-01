//! Hearing every audio track at the same places.

use std::cell::Cell;
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::{Error, Limits, Source};

use crate::bounded::{Bounded, Stop};
use crate::passage::{Heard, Take};
use crate::places::{Place, Places, Stretch, Unreached, Way};
use crate::report::Reason;

/// A track, and what was heard of it.
pub(crate) struct Track {
    /// Its place among the file's streams.
    pub(crate) stream: usize,
    /// What was heard at each place, in the order of [`Places`], or why nothing was.
    pub(crate) passages: Vec<Result<Heard, Reason>>,
    /// Times frames after one that decoded didn't.
    pub(crate) breaks: u64,
    /// Frames that decoded with part of their sound damaged.
    pub(crate) partly: u64,
    /// The limit that ended a passage before its time, if one did.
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
            breaks: 0,
            partly: 0,
            cut: None,
            undecodable: 0,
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
            Ok(Err(Unreached::NoIndex)) => Err(Reason::NoIndex),
            Ok(Err(Unreached::Missing)) => Err(Reason::Missing),
            Err(e) => Err(source_failed(source.stopped(), e)?),
        };
        // Where the passage starts: the same for every track, set by the first that sounds.
        let from = Cell::new(None);
        for track in &mut tracks {
            let gone = track.passages.iter().any(|p| is(p, Reason::Codec));
            let heard = match place {
                _ if gone => Err(Reason::Codec),
                Err(reason) => Err(reason),
                Ok(place) => {
                    // A track with nothing here would be looked for to the end of the file.
                    source.allow(left() / 4 * 3);
                    hear(source, track, &place, places.length_ms, &from, limits)?
                }
            };
            track.passages.push(heard);
        }
        if let Ok(place) = place {
            source.allow(left());
            after(&place)?;
        }
    }
    Ok(tracks)
}

fn is(passage: &Result<Heard, Reason>, reason: Reason) -> bool {
    matches!(passage, Err(r) if *r == reason)
}

/// Hears one track at one place.
fn hear<S: Source + Sync + ?Sized>(
    source: &Bounded<'_, S>,
    track: &mut Track,
    place: &Place,
    length_ms: u64,
    from: &Cell<Option<u64>>,
    limits: &Limits,
) -> Result<Result<Heard, Reason>, Error> {
    let mut take: Option<Take> = None;
    let mut full = false;
    let mut each = |audio: &Audio<'_>, speakers: &[u32], at: i64| {
        if matches!(source.stopped(), Some(Stop::Time)) {
            return Ok(ControlFlow::Break(()));
        }
        let take = match &mut take {
            Some(take) => take,
            None => {
                let rate = match audio {
                    Audio::Int(b) => b.sample_rate,
                    Audio::Float(b) => b.sample_rate,
                };
                let at_ms = at.max(0).unsigned_abs().saturating_mul(1000) / u64::from(rate.max(1));
                let start = from.get().unwrap_or(match place.way {
                    Way::Time(ms) => ms,
                    _ => at_ms.saturating_add(place.settle_ms),
                });
                from.set(Some(start));
                take.insert(Take::new(start, length_ms))
            }
        };
        let flow = take.push(audio, speakers, at)?;
        full |= flow.is_break();
        Ok(flow)
    };
    let stream = track.stream;
    let decoded = match place.way {
        Way::Cluster(at) => {
            pieria_audio::each_block_at_cluster(source, stream, limits, at, &mut each)
        }
        Way::Stretch(at, len) => {
            let stretch = Stretch::new(source, at, len);
            pieria_audio::each_block_from(&stretch, Some(stream), limits, 0, |_| {}, &mut each)
        }
        Way::Time(ms) => {
            let ns = ms.saturating_mul(1_000_000);
            pieria_audio::each_block_from(source, Some(stream), limits, ns, |_| {}, &mut each)
        }
        Way::Start => {
            pieria_audio::each_block_from(source, Some(stream), limits, 0, |_| {}, &mut each)
        }
    };
    let stop = source.stopped();
    let missed = match decoded {
        Ok(decoded) => {
            // A stretch ends wherever it does, in the middle of a frame too.
            let cut = u64::from(!full && matches!(place.way, Way::Stretch(..)));
            track.breaks += decoded.breaks.saturating_sub(cut);
            track.partly += decoded.damaged;
            match stop {
                Some(Stop::Bytes) => Reason::Bytes,
                Some(Stop::Time) => Reason::Time,
                _ => Reason::Empty,
            }
        }
        Err(e) => {
            let reason = source_failed(stop, e)?;
            track.undecodable += u64::from(reason == Reason::Damaged);
            reason
        }
    };
    if !full && matches!(missed, Reason::Bytes | Reason::Time) {
        track.cut = Some(missed);
    }
    if matches!(missed, Reason::Codec) {
        return Ok(Err(missed));
    }
    Ok(take
        .map(|take| take.heard(limits))
        .transpose()?
        .flatten()
        .ok_or(missed))
}
