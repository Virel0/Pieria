//! Copying chosen streams of a file into a Matroska file, frame for frame, as Melete's
//! make-room compression has ffmpeg copy the streams it doesn't encode
//! (`docs/decisions/matroska-copy.md`). From Matroska, [`pieria_mkv::copy_tracks`] copies the
//! chosen tracks with every chapter, tag and attachment that still applies. From MP4, each track
//! is described as Matroska describes it, with its codec's record as codec private data, its
//! language, default flag, colour, HDR metadata, rotation and Dolby Vision configuration, its
//! samples at their presentation times on the movie's timeline in milliseconds, and the file's
//! chapter list; what can't be carried is refused before anything is written.

use std::io::{Seek, Write};

use pieria_core::{Error, Limits, Source};
use pieria_mkv::WriteError;
use pieria_probe::Report;

use crate::{File, whole};

mod colour;
mod describe;
mod mp4;

/// Copies the streams at the places `streams` gives in `report` (the file's probe report), in
/// that order, from `file`, read from `source`, into a Matroska file written to `out`, within
/// `limits`. Gives the output back. A stream named twice, or one the report doesn't have, is
/// refused; so is an AVI file, and anything [`pieria_mkv::copy_tracks`] or the MP4 copy can't
/// carry.
pub fn to_matroska<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    file: &File<'_>,
    report: &Report,
    streams: &[usize],
    out: W,
    limits: &Limits,
) -> Result<W, WriteError> {
    let twice = streams
        .iter()
        .enumerate()
        .any(|(i, s)| streams.iter().skip(i + 1).any(|t| t == s));
    if twice || streams.iter().any(|&s| s >= report.streams.len()) {
        return Err(Error::Invalid {
            at: 0,
            what: "a stream named twice or not in the file",
        }
        .into());
    }
    let out = match file {
        File::Matroska(mkv) => {
            let numbers: Vec<u64> = streams
                .iter()
                .filter_map(|&s| report.streams.get(s).map(|r| r.id))
                .collect();
            pieria_mkv::copy_tracks(source, mkv, &numbers, out, limits)
        }
        File::Mp4(movie) => mp4::copy(source, movie, report, streams, out, limits),
        File::Avi(..) => Err(Error::Unsupported {
            at: 0,
            what: "copying from AVI into Matroska",
        }
        .into()),
        File::Asf(_) => Err(Error::Unsupported {
            at: 0,
            what: "copying from ASF into Matroska",
        }
        .into()),
        File::Ts(_) => Err(Error::Unsupported {
            at: 0,
            what: "copying from a transport stream into Matroska",
        }
        .into()),
        File::Ps(_) => Err(Error::Unsupported {
            at: 0,
            what: "copying from a program stream into Matroska",
        }
        .into()),
    }?;
    whole(source, file, limits)?;
    Ok(out)
}
