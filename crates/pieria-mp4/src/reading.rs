//! Every sample of chosen tracks with its data, in the order the file stores them, for the jobs
//! that copy a whole file or the rest of it: remuxing.

use std::iter::Peekable;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::movie::Movie;
use crate::samples::{Sample, Samples, samples};
use crate::{Track, fragments};

/// One sample of a track, with its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSample {
    /// Its track's ID.
    pub track: u32,
    /// Its times, place and size, as the tables or its fragment give them.
    pub sample: Sample,
    /// How long it lasts, in the media's ticks.
    pub duration: u32,
    /// Its bytes.
    pub data: Vec<u8>,
}

/// Calls `each` with every sample of `tracks` and its data, in the order they're stored: the
/// sample tables' samples by their place in the file, then the fragments' in the order the
/// file holds them. With `from`, only samples starting at or after that byte of the file, such
/// as a keyframe's offset; until the file ends or `each` says to stop. Within `limits`.
pub fn each_sample<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    tracks: &[u32],
    from: Option<u64>,
    limits: &Limits,
    each: impl FnMut(TrackSample) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let from = from.unwrap_or(0);
    let tracks: Vec<(u32, u64)> = tracks.iter().map(|&id| (id, from)).collect();
    each_sample_from(source, movie, &tracks, limits, each)
}

/// As [`each_sample`], each track given with the byte of the file its samples are read from:
/// a file may store the audio heard with a keyframe before the keyframe.
pub fn each_sample_from<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    tracks: &[(u32, u64)],
    limits: &Limits,
    mut each: impl FnMut(TrackSample) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    each_sample_location(source, movie, tracks, limits, |track, sample, duration| {
        let len = limits.allocation(u64::from(sample.size), sample.offset)?;
        let mut data = pieria_core::buffers::take(len);
        read_exact_at(source, sample.offset, &mut data)?;
        each(TrackSample {
            track,
            sample,
            duration,
            data,
        })
    })
}

/// As [`each_sample_from`], but give the track ID, sample location and duration
/// without fetching payloads. A caller can advance its clock from the index
/// before deciding which bytes to request. The caller must check sample sizes
/// and offsets before reading.
pub fn each_sample_location<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    tracks: &[(u32, u64)],
    limits: &Limits,
    mut each: impl FnMut(u32, Sample, u32) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let wanted = |track: u32, offset: u64| {
        tracks
            .iter()
            .any(|&(id, from)| id == track && offset >= from)
    };
    let ids: Vec<u32> = tracks.iter().map(|&(id, _)| id).collect();
    let mut heads = Vec::with_capacity(tracks.len());
    for &id in &ids {
        let track = movie
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or(Error::Invalid {
                at: 0,
                what: "a track the movie doesn't have",
            })?;
        heads.push(Head::new(track)?);
    }
    while let Some((head, sample)) = next_in_file(&mut heads)? {
        let (track, duration) = (head.id, head.duration_of(&sample)?);
        if wanted(track, sample.offset) && each(track, sample, duration)?.is_break() {
            return Ok(());
        }
    }
    for f in fragments(source, movie, limits).only(&ids) {
        let f = f?;
        if wanted(f.track, f.sample.offset) && each(f.track, f.sample, f.duration)?.is_break() {
            return Ok(());
        }
    }
    Ok(())
}

/// Where the walk through one track's sample tables has got to.
struct Head<'a> {
    id: u32,
    samples: Peekable<Samples<'a>>,
    /// The track's length in ticks by its tables, which ends its last sample.
    end: u64,
}

impl<'a> Head<'a> {
    fn new(track: &'a Track) -> Result<Self, Error> {
        let end = track
            .sample_tables
            .times
            .iter()
            .map(|r| u64::from(r.count).saturating_mul(u64::from(r.duration)))
            .fold(0, u64::saturating_add);
        Ok(Self {
            id: track.id,
            samples: samples(&track.sample_tables)?.peekable(),
            end,
        })
    }

    /// The duration of `sample`, the one just taken: up to the next sample's decode time, or
    /// to the track's end.
    fn duration_of(&mut self, sample: &Sample) -> Result<u32, Error> {
        let next = match self.samples.peek() {
            Some(Ok(n)) => n.decode_time,
            Some(Err(_)) | None => self.end,
        };
        u32::try_from(next.saturating_sub(sample.decode_time)).map_err(|_| Error::Invalid {
            at: sample.offset,
            what: "a sample longer than its tables can say",
        })
    }
}

/// The track whose next sample comes first in the file, and that sample.
fn next_in_file<'h, 'a>(
    heads: &'h mut [Head<'a>],
) -> Result<Option<(&'h mut Head<'a>, Sample)>, Error> {
    let mut best: Option<(usize, u64)> = None;
    for (i, head) in heads.iter_mut().enumerate() {
        match head.samples.peek() {
            Some(Err(_)) => {
                return match head.samples.next() {
                    Some(Err(e)) => Err(e),
                    _ => Ok(None),
                };
            }
            Some(Ok(s)) if best.is_none_or(|(_, at)| s.offset < at) => best = Some((i, s.offset)),
            _ => {}
        }
    }
    let Some((i, _)) = best else {
        return Ok(None);
    };
    let Some(head) = heads.get_mut(i) else {
        return Ok(None);
    };
    match head.samples.next() {
        Some(Ok(sample)) => Ok(Some((head, sample))),
        Some(Err(e)) => Err(e),
        None => Ok(None),
    }
}
