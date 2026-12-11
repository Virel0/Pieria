//! Copying a Matroska file whole into a new one: every track, chapter, tag and attachment, and
//! every frame as stored.

use std::io::{Seek, Write};
use std::ops::ControlFlow;

use pieria_core::{Limits, Source};

use super::{AttachedFile, Contents, WriteError, Writer};
use crate::{Matroska, Track, each_frame, read_attachment};

/// Copies the Matroska file `mkv` describes, read from `source`, into a new Matroska file
/// written to `out` by a [`Writer`]: its title, date, duration, tracks, chapters, tags and attached files, and every
/// frame in the order stored, at its timestamp and with its duration and lacing. Frames the file
/// stores compressed come out restored (header stripping and zlib undone), as
/// [`each_frame`] gives them; encrypted tracks, or tracks compressed otherwise, are refused.
/// Within `limits`. Gives the output back.
pub fn copy<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    mkv: &Matroska,
    out: W,
    limits: &Limits,
) -> Result<W, WriteError> {
    let tracks: Vec<Track> = mkv
        .tracks
        .iter()
        .map(|t| Track {
            compression: None,
            ..t.clone()
        })
        .collect();
    let contents = Contents {
        timestamp_scale: mkv.info.timestamp_scale,
        title: mkv.title.as_deref(),
        date_utc_ns: mkv.date_utc_ns,
        duration_ns: mkv.info.duration_ns,
        tracks: &tracks,
        chapters: &mkv.chapters,
        tags: &mkv.tags,
    };
    let mut writer = Writer::new(out, &contents, limits)?;
    for a in &mkv.attachments {
        let data = read_attachment(source, a, limits)?;
        writer.attach(&AttachedFile {
            uid: a.uid,
            name: &a.name,
            media_type: &a.media_type,
            description: a.description.as_deref(),
            data: &data,
        })?;
    }
    let numbers: Vec<u64> = tracks.iter().map(|t| t.number).collect();
    let mut failed = None;
    each_frame(source, mkv, &numbers, None, limits, |frame| {
        Ok(match writer.frame(frame) {
            Ok(()) => ControlFlow::Continue(()),
            Err(e) => {
                failed = Some(e);
                ControlFlow::Break(())
            }
        })
    })?;
    if let Some(e) = failed {
        return Err(e);
    }
    writer.finish()
}
