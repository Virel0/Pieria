//! A track's samples, worked out from its sample tables in one pass: each sample's decode time
//! from the time runs, its presentation time from the composition offsets, its place in the file
//! from the chunk runs, chunk offsets and sample sizes, and whether it's a sync sample.

use std::iter::Peekable;
use std::slice::Iter;

use pieria_core::Error;

use crate::tables::{SampleSizes, SampleTables};

/// One sample of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// Its number, counting from 1.
    pub number: u32,
    /// When it's decoded, in the media's ticks.
    pub decode_time: u64,
    /// When it's shown, in the media's ticks, before any edit list is applied.
    pub presentation_time: i64,
    /// Where it starts in the file.
    pub offset: u64,
    /// How many bytes it takes.
    pub size: u32,
    /// Whether playback can start from it.
    pub sync: bool,
}

/// The samples of the track whose tables these are, in decode order. Each is worked out as the
/// iterator reaches it, so nothing is allocated for the track's length; an error ends the walk.
pub fn samples(tables: &SampleTables) -> Result<Samples<'_>, Error> {
    Ok(Samples {
        walk: Walk::new(tables)?,
        next: 1,
        sync: tables.sync_samples.as_deref().map(|s| s.iter().peekable()),
        failed: false,
    })
}

/// The samples of a track, from [`samples`].
pub struct Samples<'a> {
    walk: Walk<'a>,
    next: u32,
    sync: Option<Peekable<Iter<'a, u32>>>,
    failed: bool,
}

impl Iterator for Samples<'_> {
    type Item = Result<Sample, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.next > self.walk.total || self.next == 0 {
            return None;
        }
        let number = self.next;
        self.next = self.next.wrapping_add(1);
        let result =
            self.walk
                .next(number)
                .map(|(decode_time, presentation_time, offset, size)| {
                    let sync = match self.sync.as_mut() {
                        None => true,
                        Some(numbers) => numbers.next_if(|&&n| n == number).is_some(),
                    };
                    Sample {
                        number,
                        decode_time,
                        presentation_time,
                        offset,
                        size,
                        sync,
                    }
                });
        self.failed = result.is_err();
        Some(result)
    }
}

/// Where the walk through the tables has got to.
struct Walk<'a> {
    t: &'a SampleTables,
    total: u32,
    decode_time: u64,
    /// The time run in use, and samples left in it.
    time: (usize, u32),
    /// The composition offset run in use, and samples left in it.
    offset: (usize, u32),
    /// The chunk run in use, the chunk (counting from 1), samples left in it, and where the
    /// next sample starts.
    chunk: (usize, u32, u32, u64),
}

impl<'a> Walk<'a> {
    fn new(t: &'a SampleTables) -> Result<Self, Error> {
        let invalid = |what| Error::Invalid { at: t.at, what };
        let total = u32::try_from(t.sizes.count())
            .map_err(|_| invalid("more samples than a track can number"))?;
        let timed: u64 = t.times.iter().map(|r| u64::from(r.count)).sum();
        if timed != u64::from(total) {
            return Err(invalid("sample times that don't cover every sample"));
        }
        let firsts_rise = t
            .chunks
            .windows(2)
            .all(|w| matches!(w, [a, b] if a.first_chunk < b.first_chunk));
        if total > 0 && (t.chunks.first().map(|r| r.first_chunk) != Some(1) || !firsts_rise) {
            return Err(invalid("chunk runs that don't start at chunk 1 and rise"));
        }
        Ok(Self {
            t,
            total,
            decode_time: 0,
            time: (0, t.times.first().map_or(0, |r| r.count)),
            offset: (0, t.composition_offsets.first().map_or(0, |r| r.count)),
            chunk: (0, 0, 0, 0),
        })
    }

    /// Sample `sample`'s decode time, presentation time, offset and size.
    fn next(&mut self, sample: u32) -> Result<(u64, i64, u64, u32), Error> {
        let decode_time = self.decode_time;
        self.decode_time = self.decode_time.saturating_add(u64::from(self.duration()?));
        let shift = self.composition_offset();
        let presentation_time = i64::try_from(decode_time)
            .ok()
            .and_then(|t| t.checked_add(i64::from(shift)))
            .ok_or(self.invalid("a presentation time out of range"))?;
        let size = match &self.t.sizes {
            SampleSizes::Constant { size, .. } => *size,
            SampleSizes::Each(sizes) => usize::try_from(sample - 1)
                .ok()
                .and_then(|i| sizes.get(i).copied())
                .ok_or(self.invalid("a sample without a size"))?,
        };
        let offset = self.place(size)?;
        Ok((decode_time, presentation_time, offset, size))
    }

    /// The current sample's duration, moving on to the next time run when this one's used up.
    fn duration(&mut self) -> Result<u32, Error> {
        while self.time.1 == 0 {
            self.time.0 += 1;
            self.time.1 = self
                .t
                .times
                .get(self.time.0)
                .ok_or(self.invalid("sample times that run out"))?
                .count;
        }
        self.time.1 -= 1;
        Ok(self.t.times.get(self.time.0).map_or(0, |r| r.duration))
    }

    /// The current sample's composition offset; 0 once the runs end (or if there are none).
    fn composition_offset(&mut self) -> i32 {
        let runs = &self.t.composition_offsets;
        while self.offset.1 == 0 && self.offset.0 < runs.len() {
            self.offset.0 += 1;
            self.offset.1 = runs.get(self.offset.0).map_or(0, |r| r.count);
        }
        if self.offset.1 == 0 {
            return 0;
        }
        self.offset.1 -= 1;
        runs.get(self.offset.0).map_or(0, |r| r.offset)
    }

    /// Where the current sample of `size` bytes starts, moving into the next chunk when this
    /// one's full.
    fn place(&mut self, size: u32) -> Result<u64, Error> {
        let (mut run, mut chunk, mut left, mut at) = self.chunk;
        while left == 0 {
            chunk = chunk
                .checked_add(1)
                .ok_or(self.invalid("too many chunks"))?;
            if self
                .t
                .chunks
                .get(run + 1)
                .is_some_and(|next| next.first_chunk <= chunk)
            {
                run += 1;
            }
            left = self.t.chunks.get(run).map_or(0, |r| r.samples_per_chunk);
            at = usize::try_from(chunk - 1)
                .ok()
                .and_then(|i| self.t.chunk_offsets.get(i).copied())
                .ok_or(self.invalid("samples past the last chunk"))?;
        }
        self.chunk = (
            run,
            chunk,
            left - 1,
            at.checked_add(u64::from(size))
                .ok_or(self.invalid("a sample past any possible file"))?,
        );
        Ok(at)
    }
}

impl Walk<'_> {
    fn invalid(&self, what: &'static str) -> Error {
        Error::Invalid {
            at: self.t.at,
            what,
        }
    }
}

#[cfg(test)]
mod tests;
