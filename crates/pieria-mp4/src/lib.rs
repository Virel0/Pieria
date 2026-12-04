//! Reading MP4 and QuickTime files, written from free specifications: Apple's QuickTime File
//! Format for atoms and the movie, track and media headers; 3GPP TS 26.244 for video sample
//! entries; ETSI TS 102 366, annex F, for audio sample entries.
//!
//! [`read`] walks the file's top-level atoms by their headers, reads the movie atom whole within
//! the [`Limits`], and returns its tracks: their timing, edits, language, handler and sample
//! descriptions, with each codec's configuration atoms (such as `avcC`, `hvcC`, `dvcC` or
//! `dOps`) kept as they are, and their sample tables. [`keyframes`] works out where playback
//! can start from those tables. The media data is never read.
//!
//! Version 1 headers (64-bit times, as used for very long files) aren't described by these
//! specifications, so they're refused as unsupported; so are QuickTime's version 1 and 2 sound
//! descriptions.

#![forbid(unsafe_code)]

mod atom;
mod entry;
mod keyframes;
mod movie;
mod tables;
mod track;

pub use atom::FourCc;
pub use entry::{Entry, EntryKind, ExtraAtom};
pub use keyframes::{Keyframe, keyframes};
pub use movie::Movie;
use pieria_core::{Error, Limits, Source};
pub use tables::{ChunkRun, OffsetRun, SampleSizes, SampleTables, TimeRun};
pub use track::{Edit, Language, Track};

/// Reads the MP4 or QuickTime file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Movie, Error> {
    movie::read(source, limits)
}

#[cfg(test)]
mod testing;
