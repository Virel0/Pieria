//! Reading Matroska and WebM files and writing Matroska, from RFC 9559 (Matroska) and RFC 8794
//! (EBML).
//!
//! [`read`] finds a file's segment and reads what describes it: its document type, timing,
//! title, tracks, chapters, tags, and the list of attached files. Only the elements that hold those are
//! read whole, within the [`Limits`]; everything else, the clusters of audio and video above
//! all, is stepped over by its size. The cues ([`read_cues`]) and an attachment's bytes
//! ([`read_attachment`]) are read only when asked for, and so are the clusters' frames: the
//! first few of chosen tracks ([`first_frames`]), or every keyframe's timestamp for a file
//! without cues ([`keyframe_timestamps`]).
//!
//! [`Writer`] writes Matroska files: what describes the file, then its frames in storage order,
//! as `docs/decisions/matroska-writer.md` lays them out; [`copy`] copies a file whole through
//! it, and [`copy_tracks`] chosen tracks of it.

#![forbid(unsafe_code)]

mod attachments;
mod blocks;
mod chapters;
mod compressed;
mod cues;
mod cut;
mod ebml;
mod frames;
mod header;
mod ids;
mod info;
mod layout;
mod media;
mod segment;
mod tags;
mod tracks;
mod write;

pub use attachments::{Attachment, read_attachment};
pub use blocks::cue::cue_prefix;
pub use blocks::cue::place::{FoundCluster, cluster_after, cued_frame, past_filling};
pub use blocks::{BlockMore, Frame, Lace, first_frames, keyframe_timestamps, keyframes_cluster};
pub use chapters::{Chapter, ChapterTitle, Edition};
pub use compressed::restored;
pub use cues::CuePoint;
pub use frames::each_frame;
pub use header::DocType;
pub use info::Info;
pub use layout::{Holds, Span, each_span};
pub use media::{Audio, Colour, Interlacing, Mastering, Projection, Video};
use pieria_core::{Error, Limits, Source};
pub use tags::{SimpleTag, Tag, TagValue};
pub use tracks::{BlockAddition, Compression, Track, TrackKind};
pub use write::{AttachedFile, Contents, WriteError, Writer, copy, copy_tracks};

/// What a Matroska or WebM file holds, as far as Pieria reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Matroska {
    /// Matroska or WebM.
    pub doc_type: DocType,
    /// The version of the format the file was written for.
    pub doc_type_version: u64,
    /// The segment's timing.
    pub info: Info,
    /// The segment's title, if it has one.
    pub title: Option<String>,
    /// When the segment was made, in nanoseconds from 2001-01-01T00:00:00 UTC, if it says.
    pub date_utc_ns: Option<i64>,
    /// The segment's own UUID, which linked segments name it by, if it has one.
    pub segment_uuid: Option<[u8; 16]>,
    /// The UUID of the segment that plays before this one, if it's linked to one.
    pub prev_uuid: Option<[u8; 16]>,
    /// The UUID of the segment that plays after this one, if it's linked to one.
    pub next_uuid: Option<[u8; 16]>,
    /// The tracks, in the order the file lists them.
    pub tracks: Vec<Track>,
    /// The chapter editions; empty if the file has no chapters.
    pub chapters: Vec<Edition>,
    /// The attached files, listed without their bytes.
    pub attachments: Vec<Attachment>,
    /// The tags; empty if the file has none.
    pub tags: Vec<Tag>,
    /// Where the segment's data starts: positions inside the segment count from here.
    segment_at: u64,
    /// Where the segment ends, if its size is known.
    segment_end: Option<u64>,
    /// Where the first cluster starts, if the walk reached one.
    first_cluster: Option<u64>,
    /// Where the cues are, if the file has them.
    cues: Option<ebml::Header>,
}

/// Reads the Matroska or WebM file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Matroska, Error> {
    segment::read(source, limits)
}

/// The cue points of the file `mkv` describes, read from `source` within `limits`; empty if the
/// file has no cues.
pub fn read_cues<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    limits: &Limits,
) -> Result<Vec<CuePoint>, Error> {
    let Some(header) = mkv.cues else {
        return Ok(Vec::new());
    };
    let body = ebml::read_body(source, &header, limits)?;
    cues::parse(&body, header.data_at, mkv.segment_at, limits)
}

#[cfg(test)]
mod testing;
