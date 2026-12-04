//! A track's sample tables (QuickTime File Format, "Sample atoms"): when each sample is decoded
//! and shown, which ones are key frames, and where each sits in the file. They're kept in their
//! compact run-length form; [`crate::keyframes`] walks them.

use pieria_core::{Error, Limits};

use crate::atom::{Reader, as_u64, children};

/// A track's sample tables, as the file stores them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SampleTables {
    /// Runs of samples with the same duration (`stts`), in decode order.
    pub times: Vec<TimeRun>,
    /// Runs of samples with the same offset from decode to presentation time (`ctts`); empty
    /// when every sample is shown in the order it's decoded.
    pub composition_offsets: Vec<OffsetRun>,
    /// The numbers (counting from 1) of the samples playback can start at (`stss`); None when
    /// every sample is one.
    pub sync_samples: Option<Vec<u32>>,
    /// Runs of chunks holding the same number of samples (`stsc`).
    pub chunks: Vec<ChunkRun>,
    /// Each sample's size in bytes (`stsz`).
    pub sizes: SampleSizes,
    /// Where each chunk starts in the file (`stco` or `co64`).
    pub chunk_offsets: Vec<u64>,
    /// Where the sample table atom's data starts, for errors about the tables.
    pub(crate) at: u64,
}

/// Consecutive samples that last the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeRun {
    /// How many samples.
    pub count: u32,
    /// How long each lasts, in the media's ticks.
    pub duration: u32,
}

/// Consecutive samples shown the same time after they're decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetRun {
    /// How many samples.
    pub count: u32,
    /// Presentation time less decode time, in the media's ticks; may be negative.
    pub offset: i32,
}

/// Consecutive chunks that hold the same number of samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRun {
    /// The first chunk of the run, counting from 1.
    pub first_chunk: u32,
    /// How many samples each of its chunks holds.
    pub samples_per_chunk: u32,
    /// Which sample description its samples use, counting from 1.
    pub description: u32,
}

/// The samples' sizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SampleSizes {
    /// Every sample has the same size.
    Constant {
        /// The size of each, in bytes.
        size: u32,
        /// How many samples.
        count: u32,
    },
    /// Each sample's size, in bytes.
    Each(Vec<u32>),
}

impl Default for SampleSizes {
    fn default() -> Self {
        Self::Each(Vec::new())
    }
}

impl SampleSizes {
    /// How many samples there are.
    pub fn count(&self) -> u64 {
        match self {
            Self::Constant { count, .. } => u64::from(*count),
            Self::Each(sizes) => as_u64(sizes.len()),
        }
    }
}

/// The sample tables in a sample table atom's `body`.
pub(crate) fn parse(body: &[u8], at: u64, limits: &Limits) -> Result<SampleTables, Error> {
    let mut t = SampleTables {
        at,
        ..SampleTables::default()
    };
    for child in children(body, at) {
        let child = child?;
        let (b, at) = (child.body, child.at);
        match &child.kind {
            b"stts" => {
                t.times = table(b, at, 8, limits, |r| {
                    Ok(TimeRun {
                        count: r.u32()?,
                        duration: r.u32()?,
                    })
                })?
            }
            b"ctts" => {
                t.composition_offsets = table(b, at, 8, limits, |r| {
                    Ok(OffsetRun {
                        count: r.u32()?,
                        offset: r.i32()?,
                    })
                })?
            }
            b"stss" => t.sync_samples = Some(table(b, at, 4, limits, |r| r.u32())?),
            b"stsc" => {
                t.chunks = table(b, at, 12, limits, |r| {
                    Ok(ChunkRun {
                        first_chunk: r.u32()?,
                        samples_per_chunk: r.u32()?,
                        description: r.u32()?,
                    })
                })?
            }
            b"stsz" => t.sizes = sizes(b, at, limits)?,
            b"stco" => t.chunk_offsets = table(b, at, 4, limits, |r| r.u32().map(u64::from))?,
            b"co64" => t.chunk_offsets = table(b, at, 8, limits, |r| r.u64())?,
            _ => {}
        }
    }
    Ok(t)
}

/// A full atom holding an entry count and that many entries of `entry_len` bytes each, read by
/// `entry`. The count is checked against the limits and against the bytes there before anything
/// is allocated for it.
fn table<T>(
    body: &[u8],
    at: u64,
    entry_len: u64,
    limits: &Limits,
    mut entry: impl FnMut(&mut Reader<'_>) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    let mut r = Reader::new(body, at);
    r.version_and_flags()?;
    let count = r.u32()?;
    let len = limits.elements(u64::from(count), at)?;
    let (rest, rest_at) = r.rest();
    if u64::from(count).saturating_mul(entry_len) > as_u64(rest.len()) {
        return Err(Error::Truncated {
            at: rest_at.saturating_add(as_u64(rest.len())),
        });
    }
    let mut entries = Vec::with_capacity(len);
    for _ in 0..count {
        entries.push(entry(&mut r)?);
    }
    Ok(entries)
}

/// The sample size atom: one size for every sample, or a size for each.
fn sizes(body: &[u8], at: u64, limits: &Limits) -> Result<SampleSizes, Error> {
    let mut r = Reader::new(body, at);
    r.version_and_flags()?;
    let size = r.u32()?;
    if size != 0 {
        // One size for every sample: nothing is kept per sample, so the count needs no limit.
        // Long PCM tracks count every audio frame as a sample and need hundreds of millions.
        return Ok(SampleSizes::Constant {
            size,
            count: r.u32()?,
        });
    }
    // A size of zero means every sample's size follows the count.
    let count = r.u32()?;
    let len = limits.elements(u64::from(count), at)?;
    let (data, data_at) = r.rest();
    if u64::from(count).saturating_mul(4) > as_u64(data.len()) {
        return Err(Error::Truncated {
            at: data_at.saturating_add(as_u64(data.len())),
        });
    }
    let mut each = Vec::with_capacity(len);
    for _ in 0..count {
        each.push(r.u32()?);
    }
    Ok(SampleSizes::Each(each))
}

#[cfg(test)]
mod tests;
