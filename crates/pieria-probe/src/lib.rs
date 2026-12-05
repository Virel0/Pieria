//! Describing a media file in Pieria's own versioned types ([`Report`]): its container, duration,
//! chapters and attachments, and each stream's codec and details, read from the container and the
//! codecs' own headers.
//!
//! [`probe`] reads Matroska and WebM files so far; MP4 and transport streams follow.

#![forbid(unsafe_code)]

mod audio;
mod codec;
mod mkv;
mod report;
pub mod speakers;
mod video;

use pieria_core::{Error, Limits, Source, read_exact_at};

pub use codec::Codec;
pub use report::{
    Attachment, Audio, AudioProfile, Chapter, Chroma, Colour, Container, Details, DolbyVision, Hdr,
    Report, SCHEMA, Stream, Subtitle, Video,
};

/// Describes the media file in `source`, within `limits`.
pub fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let mut magic = [0; 4];
    read_exact_at(source, 0, &mut magic)?;
    match magic {
        [0x1A, 0x45, 0xDF, 0xA3] => mkv::probe(source, limits),
        _ => Err(Error::Unsupported {
            at: 0,
            what: "a container Pieria doesn't describe yet",
        }),
    }
}
