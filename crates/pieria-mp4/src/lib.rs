//! Reading MP4 and QuickTime files, written from free specifications: Apple's QuickTime File
//! Format for atoms and the movie, track and media headers; 3GPP TS 26.244 for video sample
//! entries; ETSI TS 102 366, annex F, for audio sample entries.
//!
//! [`read`] walks the file's top-level atoms by their headers, reads the movie atom whole within
//! the [`Limits`], and returns its tracks: their timing, edits, references, language, handler and sample
//! descriptions, with each codec's configuration atoms (such as `avcC`, `hvcC`, `dvcC` or
//! `dOps`) kept as they are, and their sample tables. [`samples`] walks those tables to each
//! sample's times and place in the file, and [`keyframes`] keeps the ones playback can start
//! from. [`matrices`] gives each track's display matrix, which turns a picture to be shown.
//! [`each_sample`] reads the samples' data, for jobs that copy it. [`Movie::gapless`] is
//! Apple's note of an encoder's priming and padding, as observed in its files
//! (`docs/observations/m4a-gapless.md`), [`items`] the movie's metadata items, its tags, and
//! [`user_data`] any other atom of the movie's user data, such as Nero's chapter list.
//!
//! Version 1 headers (64-bit times, as used for very long files) aren't described by these
//! specifications, so they're refused as unsupported. QuickTime's version 1 and 2 sound
//! descriptions are read as Apple's QuickTime File Format describes them.

#![forbid(unsafe_code)]

mod atom;
mod cut;
mod entry;
mod fragments;
mod gapless;
mod items;
mod keyframes;
mod labels;
mod language;
mod matrix;
mod movie;
mod reading;
mod samples;
mod tables;
mod track;

pub use atom::{Atom, FourCc, each_atom};
pub use entry::{Entry, EntryKind, ExtraAtom};
pub use fragments::{FragmentDefaults, FragmentSample, Fragments, fragments};
pub use gapless::Gapless;
pub use items::{Item, items, user_data};
pub use keyframes::{Keyframe, keyframes};
pub use labels::{Labels, labels};
pub use matrix::{Matrix, Orientation, displayed, matrices, turning};
pub use movie::Movie;
use pieria_core::{Error, Limits, Source};
pub use reading::{TrackSample, each_sample, each_sample_from, each_sample_location};
pub use samples::{Sample, Samples, samples};
pub use tables::{ChunkRun, OffsetRun, SampleSizes, SampleTables, TimeRun};
pub use track::{Edit, Language, Reference, Track};

/// Reads the MP4 or QuickTime file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Movie, Error> {
    movie::read(source, limits)
}

#[cfg(test)]
mod testing;
