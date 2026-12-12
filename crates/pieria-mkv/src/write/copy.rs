//! Copying a Matroska file into a new one, whole or chosen tracks of it: every track, chapter,
//! tag and attachment, and every frame as stored.

use std::io::{Seek, Write};
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};

use super::{AttachedFile, Contents, WriteError, Writer};
use crate::{Matroska, Tag, Track, each_frame, read_attachment};

/// Copies the Matroska file `mkv` describes, read from `source`, into a new Matroska file
/// written to `out` by a [`Writer`]: its title, date, duration, segment links, tracks, chapters,
/// tags and attached files, and every frame in the order stored, at its timestamp and with its
/// duration, lacing and block additions. What the file stores compressed is written restored: frames with header
/// stripping or zlib undone, as [`each_frame`] gives them, and codec private data with zlib
/// undone. A file with a track encrypted, compressed twice, or compressed in a way the reader
/// doesn't undo (bzip2 or LZO, or header stripping on codec private data) is refused before
/// anything is written. Within `limits`. Gives the output back.
pub fn copy<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    mkv: &Matroska,
    out: W,
    limits: &Limits,
) -> Result<W, WriteError> {
    let numbers: Vec<u64> = mkv.tracks.iter().map(|t| t.number).collect();
    copy_tracks(source, mkv, &numbers, out, limits)
}

/// Copies as [`copy`] does, but only the tracks numbered in `numbers`, listed in that order,
/// with their numbers and UIDs kept. Chapters and attachments are all kept; a tag loses the
/// tracks it names that are left out, and is left out itself if it named tracks, all of them
/// left out, and no other target. A UID no track of the file has stays, as in a whole copy.
/// Only the tracks copied need to be ones the reader restores. A number the file doesn't have,
/// or one named twice, is refused.
pub fn copy_tracks<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    mkv: &Matroska,
    numbers: &[u64],
    out: W,
    limits: &Limits,
) -> Result<W, WriteError> {
    let twice = numbers
        .iter()
        .enumerate()
        .any(|(i, n)| numbers.iter().skip(i + 1).any(|m| m == n));
    let chosen: Option<Vec<&Track>> = numbers
        .iter()
        .map(|n| mkv.tracks.iter().find(|t| t.number == *n))
        .collect();
    let chosen = match chosen {
        Some(chosen) if !twice => chosen,
        _ => {
            return Err(Error::Invalid {
                at: 0,
                what: "a track the file doesn't have, or one named twice",
            }
            .into());
        }
    };
    // Each track is stored uncompressed, so all it holds must come out of the reader restored.
    if !chosen.iter().all(|t| crate::compressed::restored(t)) {
        return Err(Error::Unsupported {
            at: 0,
            what: "a track encrypted or compressed in a way the reader doesn't undo",
        }
        .into());
    }
    let tracks: Vec<Track> = chosen
        .iter()
        .map(|t| Track {
            compression: None,
            ..(*t).clone()
        })
        .collect();
    let tags = kept_tags(&mkv.tags, &mkv.tracks, &tracks);
    let contents = Contents {
        timestamp_scale: mkv.info.timestamp_scale,
        title: mkv.title.as_deref(),
        date_utc_ns: mkv.date_utc_ns,
        duration_ns: mkv.info.duration_ns,
        segment_uuid: mkv.segment_uuid,
        prev_uuid: mkv.prev_uuid,
        next_uuid: mkv.next_uuid,
        tracks: &tracks,
        chapters: &mkv.chapters,
        tags: &tags,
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

/// The tags that still apply once only `copied` of the file's `tracks` are copied: each loses the
/// tracks it names that are left out, and one that named tracks, all of them left out, and
/// nothing else is dropped. A UID no track of the file has is kept as it is, as a whole copy
/// keeps it.
fn kept_tags(tags: &[Tag], tracks: &[Track], copied: &[Track]) -> Vec<Tag> {
    let left_out = |uid: &u64| {
        tracks.iter().any(|t| t.uid == Some(*uid)) && !copied.iter().any(|t| t.uid == Some(*uid))
    };
    tags.iter()
        .filter_map(|tag| {
            let track_uids: Vec<u64> = tag
                .track_uids
                .iter()
                .copied()
                .filter(|u| !left_out(u))
                .collect();
            let other_targets = !tag.edition_uids.is_empty()
                || !tag.chapter_uids.is_empty()
                || !tag.attachment_uids.is_empty();
            let dropped = !tag.track_uids.is_empty() && track_uids.is_empty() && !other_targets;
            (!dropped).then(|| Tag {
                track_uids,
                ..tag.clone()
            })
        })
        .collect()
}
