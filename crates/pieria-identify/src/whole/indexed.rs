//! MP4 and AVI, whose indexes say where every packet is.

use pieria_core::{Error, Limits, Source};
use pieria_mp4::{Movie, SampleSizes, Track};

use super::framed::after;
use super::listed::{add, gaps};
use super::{Found, chunks, ns};
use crate::part::read;
use crate::report::Place;
use crate::stray::Stray;

/// MP4 and QuickTime: which samples the file still holds, against the movie's duration.
pub(super) fn mp4<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let movie = pieria_mp4::read(source, limits)?;
    let size = source.size().unwrap_or(0);
    let mut ends = vec![None; movie.tracks.len()];
    let (mut needed, mut count, mut runs) = (0, 0, Vec::new());
    for (track, end) in movie.tracks.iter().zip(&mut ends) {
        for sample in pieria_mp4::samples(&track.sample_tables)? {
            let s = sample?;
            count += 1;
            limits.elements(count, s.offset)?;
            let last = s.offset.saturating_add(u64::from(s.size));
            needed = needed.max(last);
            add(&mut runs, s.offset, last);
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
        add(&mut runs, f.sample.offset, last);
        let place = movie.tracks.iter().position(|t| t.id == f.track);
        if let Some(end) = place.and_then(|i| ends.get_mut(i)).filter(|_| last <= size) {
            let shown = f.sample.presentation_time;
            *end = (*end).max(Some(shown.saturating_add(f.duration.into())));
        }
    }
    // Old QuickTime sound gives each sample's size as 1, whatever it is: its samples can't be told
    // from other data.
    let sized = |t: &Track| !matches!(t.sample_tables.sizes, SampleSizes::Constant { size: 1, .. });
    let runs = movie.tracks.iter().all(sized).then_some(runs);
    // What runs past the end and is no atom of the format isn't a part of it cut short.
    let all_atoms = atoms(source, runs, limits, stray)?;
    let cut = needed > size || (all_atoms && movie.ends_early(source, limits).is_some());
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

/// Notes what in an MP4 file is no atom of its format, and what of its media data none of `runs`,
/// where its samples are, covers, if that's known. Gives whether they're atoms to the file's end.
fn atoms<S: Source + ?Sized>(
    source: &S,
    runs: Option<Vec<(u64, u64)>>,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<bool, Error> {
    let size = source.size().unwrap_or(0);
    let (mut data, mut other) = (Vec::new(), None);
    let stop = pieria_mp4::each_atom(source, limits, |a| {
        let end = a.end.min(size);
        match &a.kind.bytes() {
            b"mdat" => data.push((a.data_at, end)),
            b"free" | b"skip" | b"wide" => {
                // Editors free a movie atom they've written anew by its type alone.
                let old = read(source, a.data_at, 8)?.ends_with(b"mvhd");
                if !old {
                    stray.padding(a.data_at, end)?;
                }
            }
            // Its own 16 bytes of type say what's in it, and any program may have its own.
            b"uuid" => stray.foreign(Place::UnknownPart, a.data_at.saturating_add(16), end)?,
            kind if KNOWN.contains(&kind) => {}
            _ if a.end <= size => stray.block(Place::UnknownPart, a.at, a.end)?,
            // Not an atom at all, as it has neither a known type nor room for its size.
            _ => other = Some(a.at),
        }
        Ok(())
    })?;
    let between = runs.map(|runs| gaps(&data, runs));
    for (at, end) in between.unwrap_or_default() {
        stray.block(Place::MediaData, at, end)?;
    }
    after(source, other.unwrap_or(stop).min(size), stray)?;
    Ok(other.is_none())
}

/// The other atoms found at a file's top level: those Apple's QuickTime File Format puts there, and
/// those packagers of streams do.
const KNOWN: &[&[u8; 4]] = &[
    b"ftyp", b"styp", b"moov", b"moof", b"mfra", b"sidx", b"ssix", b"prft", b"emsg", b"meta",
    b"pdin", b"udta", b"pnot", b"PICT", b"imda",
];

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
pub(super) fn avi<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let avi = pieria_avi::read(source, limits)?;
    let index = pieria_avi::read_index(source, &avi, limits)?;
    let mut runs = Vec::new();
    for e in index.streams.iter().flatten() {
        // Its header's 8 bytes, and the byte that makes its length even.
        let end = e.offset.saturating_add(u64::from(e.size));
        add(
            &mut runs,
            e.offset.saturating_sub(8),
            end.next_multiple_of(2),
        );
    }
    chunks::avi(source, runs, limits, stray)?;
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
