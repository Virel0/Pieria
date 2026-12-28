//! Reading ASF files (`.wmv`, `.wma`, `.asf`), as ffmpeg writes them.
//!
//! No specification of ASF is free to use, so the layout was learned from files ffmpeg made and
//! from what ffprobe says of them and of copies changed by hand, both run as black boxes:
//! `docs/observations/asf.md` records each field with the experiment that shows it. What ffmpeg
//! was never seen to write is refused as unsupported, not guessed at.
//!
//! [`read`] reads the header whole, within the [`Limits`]: the file's times, its streams and
//! what's said of them, its tags and chapters. [`each_frame`] puts the frames of chosen streams
//! together from the data packets, all of one size, that follow. [`read_index`] reads the index
//! after them, and [`keyframes`] lists a video stream's keyframes with the times they're shown.

#![forbid(unsafe_code)]

mod fields;
mod frames;
mod header;
mod index;
mod keyframes;
mod object;
mod packet;
#[cfg(test)]
mod testing;

use pieria_core::{Error, Limits, Source};

pub use frames::{Frame, each_frame};
pub use header::{Chapter, FileInfo, Format, Stream};
pub use index::{Index, read_index};
pub use keyframes::{Keyframe, keyframes};

use object::{DATA, HEADER, content, object};

/// The size of the data object before its first packet: its head, an identifier, how many packets
/// follow, and two bytes.
const DATA_HEAD: u64 = 50;

/// What an ASF file holds, as far as Pieria reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asf {
    /// The file's sizes and times.
    pub file: FileInfo,
    /// The streams, in the order the header lists them.
    pub streams: Vec<Stream>,
    /// The tags, as (name, value) pairs in the file's order, named as the file names them; those
    /// it tells by their place are `title`, `artist`, `copyright` and `comment`.
    pub tags: Vec<(String, String)>,
    /// The chapters, in the file's order.
    pub chapters: Vec<Chapter>,
    /// Where the first data packet starts.
    packets_at: u64,
    /// Where the data packets end, if the file says.
    packets_end: Option<u64>,
}

/// Whether a file whose first bytes are `start` is an ASF file.
pub fn is_asf(start: &[u8]) -> bool {
    start.starts_with(&HEADER)
}

/// Reads the header of the ASF file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Asf, Error> {
    let head = object(source, 0)?;
    if head.id != HEADER {
        return Err(Error::Unsupported {
            at: 0,
            what: "a file that isn't ASF",
        });
    }
    let found = header::parse(&content(source, &head, limits)?, head.content_at(), limits)?;
    let file = found.file.ok_or(Error::Invalid {
        at: 0,
        what: "an ASF header without the file's times and packet size",
    })?;
    if file.packet_size == 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "an ASF file with data packets of no size",
        });
    }
    let data = object(source, head.end())?;
    if data.id != DATA {
        return Err(Error::Unsupported {
            at: data.at,
            what: "an ASF object of a kind not seen before the data",
        });
    }
    Ok(Asf {
        file,
        streams: found.streams,
        tags: found.tags,
        chapters: found.chapters,
        packets_at: data.at.saturating_add(DATA_HEAD),
        // A file written to a pipe gives the size of the object without its packets.
        packets_end: (data.size > DATA_HEAD).then(|| data.end()),
    })
}

#[cfg(test)]
mod tests;
