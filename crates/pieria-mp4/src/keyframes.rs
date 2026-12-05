//! The key frames of a track: its samples ([`crate::samples`]) that the sync sample table
//! marks, or all of them when it has none.

use pieria_core::{Error, Limits};

use crate::atom::as_u64;

use crate::samples::samples;
use crate::tables::SampleTables;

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
    let mut found = Vec::new();
    for sample in samples(tables)? {
        let sample = sample?;
        if !sample.sync {
            continue;
        }
        // A table can claim far more key frames than its file could hold samples for.
        let count = as_u64(found.len()).saturating_add(1);
        limits.elements(count, tables.at)?;
        let bytes = count.saturating_mul(as_u64(size_of::<Keyframe>()));
        limits.allocation(bytes, tables.at)?;
        found.push(Keyframe {
            sample: sample.number,
            decode_time: sample.decode_time,
            presentation_time: sample.presentation_time,
            offset: sample.offset,
            size: sample.size,
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
