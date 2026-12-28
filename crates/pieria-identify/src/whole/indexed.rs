//! MP4 and AVI, whose indexes say where every packet is.

use pieria_core::{Error, Limits, Source};
use pieria_mp4::{Movie, Track};

use super::{Found, ns};

/// MP4 and QuickTime: which samples the file still holds, against the movie's duration.
pub(super) fn mp4<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Found, Error> {
    let movie = pieria_mp4::read(source, limits)?;
    let size = source.size().unwrap_or(0);
    let mut ends = vec![None; movie.tracks.len()];
    let (mut needed, mut count) = (0, 0);
    for (track, end) in movie.tracks.iter().zip(&mut ends) {
        for sample in pieria_mp4::samples(&track.sample_tables)? {
            let s = sample?;
            count += 1;
            limits.elements(count, s.offset)?;
            let last = s.offset.saturating_add(u64::from(s.size));
            needed = needed.max(last);
            if last <= size {
                // The next sample's decode time ends this one's.
                *end = (*end).max(Some(s.presentation_time));
            }
        }
    }
    for f in pieria_mp4::fragments(source, &movie, limits) {
        let f = match f {
            Ok(f) => f,
            Err(e @ Error::Read { .. }) => return Err(e),
            // Where a file cut short ends.
            Err(_) => break,
        };
        count += 1;
        limits.elements(count, f.sample.offset)?;
        let last = f.sample.offset.saturating_add(u64::from(f.sample.size));
        needed = needed.max(last);
        let place = movie.tracks.iter().position(|t| t.id == f.track);
        if let Some(end) = place.and_then(|i| ends.get_mut(i)).filter(|_| last <= size) {
            let shown = f.sample.presentation_time;
            *end = (*end).max(Some(shown.saturating_add(f.duration.into())));
        }
    }
    let cut = needed > size || movie.ends_early(source, limits).is_some();
    // A fragmented file's header may count only the samples before its first fragment.
    let total = Some(movie.duration).filter(|d| *d > 0 && !movie.fragmented);
    let placed = movie.tracks.iter().zip(&ends).enumerate();
    Ok(Found {
        cut_short: Some(cut),
        expected_size: (needed > size).then_some(needed),
        duration_ns: total.and_then(|d| ns(d, movie.timescale.into())),
        ends: placed
            .filter_map(|(i, (t, end))| Some((i, on_movie(&movie, t, (*end)?))))
            .collect(),
        ..Found::default()
    })
}

/// A time of `track`'s on the movie's timeline, no later than its edits play to.
fn on_movie(movie: &Movie, track: &Track, ticks: i64) -> u64 {
    let end = pieria_probe::on_movie(movie, track, ticks);
    let end = u64::try_from(end).unwrap_or(0);
    let edits = track.edits.iter().map(|e| e.duration);
    match ns(edits.fold(0, u64::saturating_add), movie.timescale.into()) {
        Some(played) if played > 0 => end.min(played),
        _ => end,
    }
}

/// AVI: the chunks its index lists that the file still holds, against its headers' lengths.
pub(super) fn avi<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Found, Error> {
    let avi = pieria_avi::read(source, limits)?;
    let index = pieria_avi::read_index(source, &avi, limits)?;
    let mut found = Found {
        cut_short: Some(avi.cut_short),
        ..Found::default()
    };
    for (i, (s, entries)) in avi.streams.iter().zip(&index.streams).enumerate() {
        let time = |ticks: u64| ns(ticks.saturating_mul(u64::from(s.scale)), s.rate.into());
        let mut clock = pieria_avi::Timeline::new(s);
        let places = entries.iter().filter_map(|e| clock.place(e.size));
        let held = places.map(|(at, len)| at.saturating_add(len)).max();
        found.ends.extend(held.and_then(time).map(|end| (i, end)));
        let header = u64::from(s.length).saturating_add(u64::from(s.start));
        if s.length > 0 {
            found.duration_ns = found.duration_ns.max(time(header));
        }
    }
    Ok(found)
}
