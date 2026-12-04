//! Reading Matroska and WebM files, written from RFC 9559 (Matroska) and RFC 8794 (EBML).
//!
//! [`read`] finds a file's segment and reads what describes it: its document type, timing, and
//! tracks. Only the elements that hold those are read whole, within the [`Limits`]; everything
//! else, the clusters of audio and video above all, is stepped over by its size.

#![forbid(unsafe_code)]

mod ebml;
mod header;
mod ids;
mod info;
mod media;
mod segment;
mod tracks;

pub use header::DocType;
pub use info::Info;
pub use media::{Audio, Colour, Interlacing, Video};
use pieria_core::{Error, Limits, Source};
pub use tracks::{BlockAddition, Compression, Track, TrackKind};

/// What a Matroska or WebM file holds, as far as Pieria reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Matroska {
    /// Matroska or WebM.
    pub doc_type: DocType,
    /// The version of the format the file was written for.
    pub doc_type_version: u64,
    /// The segment's timing.
    pub info: Info,
    /// The tracks, in the order the file lists them.
    pub tracks: Vec<Track>,
}

/// Reads the Matroska or WebM file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Matroska, Error> {
    segment::read(source, limits)
}

#[cfg(test)]
mod testing;
