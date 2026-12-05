//! The samples of a fragmented file: those in the movie fragments (`moof`) after the movie
//! atom, track fragment by track fragment, with the defaults the movie extends atom (`mvex`)
//! gives each track. These atoms are defined only in a paid ISO standard, so their layouts were
//! learned by observation: `docs/observations/mp4-fragments.md` says what was observed and how
//! each field read here was confirmed. Forms not observed are refused as unsupported.

use std::collections::VecDeque;

use pieria_core::{Error, Limits, Source};

use crate::atom::{Reader, as_u64, children, read_body, read_header};
use crate::movie::Movie;
use crate::samples::Sample;
use crate::tables::SampleTables;

/// What a track's fragments default to when they don't say (`trex`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FragmentDefaults {
    /// The track's ID.
    pub track: u32,
    /// The sample description, counting from 1.
    pub description: u32,
    /// A sample's duration, in the media's ticks.
    pub duration: u32,
    /// A sample's size in bytes.
    pub size: u32,
    /// A sample's flags.
    pub flags: u32,
}

/// One sample from a movie fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FragmentSample {
    /// The track it belongs to.
    pub track: u32,
    /// The sample, numbered on from the track's samples in the movie atom.
    pub sample: Sample,
    /// How long it lasts, in the media's ticks.
    pub duration: u32,
}

/// The track fragment header flags observed, and what each adds.
const BASE_OFFSET: u32 = 0x1;
const DESCRIPTION: u32 = 0x2;
const DEFAULT_DURATION: u32 = 0x8;
const DEFAULT_SIZE: u32 = 0x10;
const DEFAULT_FLAGS: u32 = 0x20;
const BASE_IS_MOOF: u32 = 0x2_0000;
const TFHD_OBSERVED: u32 =
    BASE_OFFSET | DESCRIPTION | DEFAULT_DURATION | DEFAULT_SIZE | DEFAULT_FLAGS | BASE_IS_MOOF;

/// The track run flags observed. Every run observed had a data offset.
const DATA_OFFSET: u32 = 0x1;
const FIRST_FLAGS: u32 = 0x4;
const DURATIONS: u32 = 0x100;
const SIZES: u32 = 0x200;
const COMPOSITION: u32 = 0x800;
const TRUN_OBSERVED: u32 = DATA_OFFSET | FIRST_FLAGS | DURATIONS | SIZES | COMPOSITION;

/// The sample flag bit that marks a sample playback can't start from.
const NON_SYNC: u32 = 0x1_0000;

/// The samples in `movie`'s fragments, in file order, read from `source` within `limits`. Empty
/// for a file that isn't fragmented. One movie fragment is held at a time.
pub fn fragments<'a, S: Source + ?Sized>(
    source: &'a S,
    movie: &'a Movie,
    limits: &'a Limits,
) -> Fragments<'a, S> {
    let next = movie
        .tracks
        .iter()
        .map(|t| (t.id, start(&t.sample_tables)))
        .collect();
    Fragments {
        source,
        movie,
        limits,
        at: movie.fragmented.then_some(0),
        steps: 0,
        next,
        pending: VecDeque::new(),
    }
}

/// Where a track's fragments carry on from: past its samples in the movie atom.
fn start(tables: &SampleTables) -> (u32, u64) {
    let count = u32::try_from(tables.sizes.count()).unwrap_or(u32::MAX);
    let ticks = tables
        .times
        .iter()
        .map(|r| u64::from(r.count) * u64::from(r.duration))
        .fold(0u64, u64::saturating_add);
    (count, ticks)
}

/// The samples in a file's fragments, from [`fragments`]. An error ends the walk.
pub struct Fragments<'a, S: Source + ?Sized> {
    source: &'a S,
    movie: &'a Movie,
    limits: &'a Limits,
    /// Where the next top-level atom starts; None once the walk is over.
    at: Option<u64>,
    steps: u64,
    /// Each track's ID, with the number of its last sample so far.
    next: Vec<(u32, (u32, u64))>,
    pending: VecDeque<FragmentSample>,
}

impl<S: Source + ?Sized> Iterator for Fragments<'_, S> {
    type Item = Result<FragmentSample, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(sample) = self.pending.pop_front() {
                return Some(Ok(sample));
            }
            let at = self.at?;
            match self.step(at) {
                Ok(()) => {}
                Err(e) => {
                    self.at = None;
                    return Some(Err(e));
                }
            }
        }
    }
}

impl<S: Source + ?Sized> Fragments<'_, S> {
    /// Reads the top-level atom at `at`, and the samples in it if it's a movie fragment.
    fn step(&mut self, at: u64) -> Result<(), Error> {
        if self.source.size().is_some_and(|size| at >= size) {
            self.at = None;
            return Ok(());
        }
        self.steps = self.steps.saturating_add(1);
        self.limits.elements(self.steps, at)?;
        let header = read_header(self.source, at)?;
        self.at = header.end;
        if &header.kind == b"moof" {
            let body = read_body(self.source, &header, self.limits)?;
            self.movie_fragment(&body, at, header.data_at)?;
        }
        Ok(())
    }

    /// The samples of each track fragment in a movie fragment that starts at `start`.
    fn movie_fragment(&mut self, body: &[u8], start: u64, data_at: u64) -> Result<(), Error> {
        // Where the previous track fragment's data ended: the next one's base if it gives none.
        let mut previous_end = None;
        for child in children(body, data_at) {
            let child = child?;
            if &child.kind != b"traf" {
                continue;
            }
            let base = previous_end.unwrap_or(start);
            previous_end = Some(self.track_fragment(child.body, child.at, start, base)?);
        }
        Ok(())
    }

    /// A track fragment's samples, queued; returns where its data ends.
    fn track_fragment(
        &mut self,
        body: &[u8],
        at: u64,
        moof: u64,
        implied_base: u64,
    ) -> Result<u64, Error> {
        let mut header = None;
        let mut decode_time = None;
        for child in children(body, at) {
            let child = child?;
            match &child.kind {
                b"tfhd" => header = Some(self.fragment_header(child.body, child.at)?),
                b"tfdt" => decode_time = Some(fragment_decode_time(child.body, child.at)?),
                _ => {}
            }
        }
        let (track, flags, base, defaults) = header.ok_or(Error::Invalid {
            at,
            what: "a track fragment without its header",
        })?;
        let decode_time = decode_time.ok_or(Error::Unsupported {
            at,
            what: "a track fragment without a decode time, as no file observed had",
        })?;
        let base = match base {
            Some(offset) => offset,
            None if flags & BASE_IS_MOOF != 0 => moof,
            None => implied_base,
        };
        let state = self
            .next
            .iter_mut()
            .find(|(id, _)| *id == track)
            .map(|(_, s)| s)
            .ok_or(Error::Invalid {
                at,
                what: "a track fragment for a track the movie doesn't have",
            })?;
        state.1 = decode_time;
        let mut end = base;
        for child in children(body, at) {
            let child = child?;
            if &child.kind == b"trun" {
                let run = Run {
                    track,
                    base,
                    defaults,
                };
                end = run.samples(child.body, child.at, state, &mut self.pending, self.limits)?;
            }
        }
        Ok(end)
    }

    /// A track fragment header: the track, its flags, its base offset if it gives one, and the
    /// sample defaults, its own over the track's.
    fn fragment_header(
        &self,
        body: &[u8],
        at: u64,
    ) -> Result<(u32, u32, Option<u64>, Defaults), Error> {
        let mut r = Reader::new(body, at);
        let (_, flags) = r.version_and_flags()?;
        if flags & !TFHD_OBSERVED != 0 {
            return Err(Error::Unsupported {
                at,
                what: "track fragment header flags not observed",
            });
        }
        let track = r.u32()?;
        let trex = self
            .movie
            .fragment_defaults
            .iter()
            .find(|d| d.track == track);
        let mut d = Defaults {
            duration: trex.map_or(0, |t| t.duration),
            size: trex.map_or(0, |t| t.size),
            flags: trex.map_or(0, |t| t.flags),
        };
        let base = (flags & BASE_OFFSET != 0).then(|| r.u64()).transpose()?;
        if flags & DESCRIPTION != 0 {
            r.u32()?;
        }
        if flags & DEFAULT_DURATION != 0 {
            d.duration = r.u32()?;
        }
        if flags & DEFAULT_SIZE != 0 {
            d.size = r.u32()?;
        }
        if flags & DEFAULT_FLAGS != 0 {
            d.flags = r.u32()?;
        }
        Ok((track, flags, base, d))
    }
}

/// A track fragment's decode time (`tfdt`): 32 bits in version 0, 64 in version 1.
fn fragment_decode_time(body: &[u8], at: u64) -> Result<u64, Error> {
    let mut r = Reader::new(body, at);
    match r.version_and_flags()?.0 {
        0 => Ok(u64::from(r.u32()?)),
        1 => r.u64(),
        _ => Err(Error::Unsupported {
            at,
            what: "a track fragment decode time version other than 0 and 1",
        }),
    }
}

/// The sample defaults in force for a track fragment.
#[derive(Debug, Clone, Copy)]
struct Defaults {
    duration: u32,
    size: u32,
    flags: u32,
}

/// What a track run needs from its track fragment.
struct Run {
    track: u32,
    base: u64,
    defaults: Defaults,
}

impl Run {
    /// Queues a track run's samples, moving the track's sample number and decode time on;
    /// returns where its data ends.
    fn samples(
        &self,
        body: &[u8],
        at: u64,
        state: &mut (u32, u64),
        out: &mut VecDeque<FragmentSample>,
        limits: &Limits,
    ) -> Result<u64, Error> {
        let mut r = Reader::new(body, at);
        let (version, flags) = r.version_and_flags()?;
        if version > 1 || flags & !TRUN_OBSERVED != 0 || flags & DATA_OFFSET == 0 {
            return Err(Error::Unsupported {
                at,
                what: "a track run version or flags not observed",
            });
        }
        let count = r.u32()?;
        limits.elements(as_u64(out.len()).saturating_add(u64::from(count)), at)?;
        let mut offset =
            self.base
                .checked_add_signed(i64::from(r.i32()?))
                .ok_or(Error::Invalid {
                    at,
                    what: "a track run whose data offset falls before the file",
                })?;
        let first_flags = (flags & FIRST_FLAGS != 0).then(|| r.u32()).transpose()?;
        for i in 0..count {
            let field = |r: &mut Reader<'_>, bit: u32, default: u32| {
                if flags & bit != 0 {
                    r.u32()
                } else {
                    Ok(default)
                }
            };
            let duration = field(&mut r, DURATIONS, self.defaults.duration)?;
            let size = field(&mut r, SIZES, self.defaults.size)?;
            let sample_flags = first_flags
                .filter(|_| i == 0)
                .unwrap_or(self.defaults.flags);
            let composition = match (flags & COMPOSITION != 0, version) {
                (false, _) => 0,
                (true, 0) => i64::from(r.u32()?),
                (true, _) => i64::from(r.i32()?),
            };
            let (number, decode_time) = state;
            *number = number.saturating_add(1);
            out.push_back(FragmentSample {
                track: self.track,
                sample: Sample {
                    number: *number,
                    decode_time: *decode_time,
                    presentation_time: i64::try_from(*decode_time)
                        .unwrap_or(i64::MAX)
                        .saturating_add(composition),
                    offset,
                    size,
                    sync: sample_flags & NON_SYNC == 0,
                },
                duration,
            });
            *decode_time = decode_time.saturating_add(u64::from(duration));
            offset = offset.saturating_add(u64::from(size));
        }
        Ok(offset)
    }
}

/// The movie extends atom's per-track defaults (`trex`).
pub(crate) fn defaults(
    body: &[u8],
    at: u64,
    limits: &Limits,
) -> Result<Vec<FragmentDefaults>, Error> {
    let mut out = Vec::new();
    for child in children(body, at) {
        let child = child?;
        if &child.kind != b"trex" {
            continue;
        }
        limits.elements(as_u64(out.len()).saturating_add(1), child.at)?;
        let mut r = Reader::new(child.body, child.at);
        r.version_and_flags()?;
        out.push(FragmentDefaults {
            track: r.u32()?,
            description: r.u32()?,
            duration: r.u32()?,
            size: r.u32()?,
            flags: r.u32()?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
