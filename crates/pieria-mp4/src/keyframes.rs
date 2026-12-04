//! The key frames of a track, worked out from its sample tables in one pass: each sample's
//! decode time from the time runs, its presentation time from the composition offsets, and its
//! place in the file from the chunk runs, chunk offsets and sample sizes.

use pieria_core::{Error, Limits};

use crate::atom::as_u64;

use crate::tables::{SampleSizes, SampleTables};

/// A sample playback can start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keyframe {
    /// The sample's number, counting from 1.
    pub sample: u32,
    /// When it's decoded, in the media's ticks.
    pub decode_time: u64,
    /// When it's shown, in the media's ticks, before any edit list is applied.
    pub presentation_time: i64,
    /// Where it starts in the file.
    pub offset: u64,
    /// How many bytes it takes.
    pub size: u32,
}

/// The key frames of the track whose tables these are, in decode order, within `limits`. A
/// fragmented file's tables are empty, so its key frames come from its fragments instead.
pub fn keyframes(tables: &SampleTables, limits: &Limits) -> Result<Vec<Keyframe>, Error> {
    let mut walk = Walk::new(tables)?;
    let mut found = Vec::new();
    let mut sync = tables
        .sync_samples
        .as_deref()
        .map(|s| s.iter().copied().peekable());
    for sample in 1..=walk.total {
        let (decode_time, presentation_time, offset, size) = walk.next(sample)?;
        let key = match sync.as_mut() {
            None => true,
            Some(numbers) => numbers.next_if_eq(&sample).is_some(),
        };
        if key {
            // A table can claim far more key frames than its file could hold samples for.
            let count = as_u64(found.len()).saturating_add(1);
            limits.elements(count, tables.at)?;
            let bytes = count.saturating_mul(as_u64(size_of::<Keyframe>()));
            limits.allocation(bytes, tables.at)?;
            found.push(Keyframe {
                sample,
                decode_time,
                presentation_time,
                offset,
                size,
            });
        }
    }
    Ok(found)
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
