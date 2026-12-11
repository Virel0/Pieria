//! Subtitles to burn in from a track of a Matroska or WebM file (`--subtitles FILE
//! [--subtitle-stream N]`): a text track (`S_TEXT/ASS`, `S_TEXT/SSA`, `S_TEXT/UTF8`, WebVTT)
//! read whole as `pieria-subs` reads it, its script from the CodecPrivate; or a picture track
//! (`S_HDMV/PGS`, `S_VOBSUB`, `S_DVBSUB`) held as stored and decoded as it shows
//! ([`super::pictures`]). The fonts attached to the file are offered to the renderer too.
//!
//! Times are moved onto the pictures' timeline: the first video track's first picture, the
//! earliest of its first frames, is time zero, as the decoded stream's first picture is; a
//! file without a video track keeps its own times. A text block without a BlockDuration lasts
//! as RFC 9559 says ([`pieria_subs::durations`]); a picture packet without one has the track's
//! DefaultDuration, or none, so the picture lasts until the next.

use std::fs::File;
use std::ops::ControlFlow;
use std::sync::Arc;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::{Matroska, TrackKind};
use pieria_probe::{Container, Details};
use pieria_subs::Subtitles;
use pieria_subs::styles::{YcbcrMatrix, ycbcr_matrix};

use super::pictures::{Held, Track};
use super::{Kind, is_font};
use crate::{Failure, failure};

/// The most frames a decoder holds back to put pictures in display order (H.264's and H.265's
/// largest reordering); the first picture shown is the earliest of the first this many.
const REORDERED: usize = 16;

/// The most bytes of one track's blocks held, in allocations of `Limits`: a feature's picture
/// subtitles run to tens of megabytes.
const TRACK_ALLOCATIONS: u64 = 4;

/// What
/// What was read from the file: the subtitles, how their colours are coded, and the fonts
/// attached.
pub(super) struct Found {
    pub(super) kind: Kind,
    pub(super) ycbcr: YcbcrMatrix,
    pub(super) fonts: Vec<Arc<Vec<u8>>>,
}

/// The subtitle stream at `stream` in the probe's report of `file` (by default its first),
/// within `limits`, with at most `room` more fonts and bytes of fonts taken from its
/// attachments.
pub(super) fn read(
    file: &File,
    stream: Option<usize>,
    room: (usize, u64),
    limits: &Limits,
) -> Result<Found, Failure> {
    let report = pieria_probe::probe(file, limits).map_err(failure)?;
    if !matches!(report.container, Container::Matroska | Container::WebM) {
        return Err(Failure::new(
            4,
            "--subtitles takes a subtitle file, or a Matroska or WebM file",
        ));
    }
    let chosen = match stream {
        Some(index) => report.streams.get(index),
        None => report
            .streams
            .iter()
            .find(|s| matches!(s.details, Details::Subtitle(_))),
    }
    .filter(|s| matches!(s.details, Details::Subtitle(_)))
    .ok_or(Failure::new(4, "the file has no such subtitle stream"))?;
    let mkv = pieria_mkv::read(file, limits).map_err(failure)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.number == chosen.id)
        .ok_or(Failure::new(5, "a track the file doesn't have"))?;
    let anchor = first_picture(file, &mkv, limits).map_err(failure)?;
    let blocks = blocks(file, &mkv, track.number, anchor, limits).map_err(failure)?;
    let (kind, ycbcr) = kind(track, blocks, limits).map_err(failure)?;
    Ok(Found {
        kind,
        ycbcr,
        fonts: fonts(file, &mkv, room, limits),
    })
}

/// The subtitles of `track` from its `blocks`, and how their colours are coded: a picture
/// track's packets held as stored, or a text track read whole.
fn kind(
    track: &pieria_mkv::Track,
    blocks: Vec<Block>,
    limits: &Limits,
) -> Result<(Kind, YcbcrMatrix), Error> {
    let default = track
        .default_duration_ns
        .map(|d| i64::try_from(d).unwrap_or(i64::MAX));
    let picture = Track {
        codec_id: track.codec_id.clone(),
        private: track.codec_private.clone(),
        packets: Vec::new(),
    };
    if picture.decoder().is_some() {
        let packets = blocks
            .into_iter()
            .map(|(pts_ns, duration_ns, data)| Held {
                pts_ns,
                duration_ns: duration_ns.or(default),
                data,
            })
            .collect();
        // Picture subtitles are R'G'B' coded as the video is, as ffmpeg's overlay codes them
        // (docs/observations/subtitle-burn-in.md).
        let track = Track { packets, ..picture };
        return Ok((Kind::Pictures(Arc::new(track)), YcbcrMatrix::Video));
    }
    let subtitles = text(
        &track.codec_id,
        &track.codec_private,
        &blocks,
        default,
        limits,
    )?;
    let ycbcr = subtitles
        .script
        .as_ref()
        .map_or(YcbcrMatrix::Bt601 { full_range: false }, ycbcr_matrix);
    Ok((Kind::Text(Arc::new(subtitles)), ycbcr))
}

/// When the first video track's first picture is shown, in nanoseconds on the file's own
/// timeline: the earliest timestamp among its first [`REORDERED`] frames. Zero without a
/// video track, or one whose frames can't be read.
fn first_picture<S: Source + ?Sized>(
    file: &S,
    mkv: &Matroska,
    limits: &Limits,
) -> Result<i64, Error> {
    let Some(video) = mkv.tracks.iter().find(|t| t.kind == TrackKind::Video) else {
        return Ok(0);
    };
    let frames = pieria_mkv::first_frames(file, mkv, &[video.number], REORDERED, limits)?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    Ok(frames
        .iter()
        .map(|f| f.timestamp.saturating_mul(scale))
        .min()
        .unwrap_or(0))
}

/// A block's time on the pictures' timeline, its BlockDuration if it has one, both in
/// nanoseconds, and its data.
type Block = (i64, Option<i64>, Vec<u8>);

/// Every block of track `number`, its time less `anchor`, the bytes of all of them within
/// [`TRACK_ALLOCATIONS`] of `limits` and their number within its element limit.
fn blocks<S: Source + ?Sized>(
    file: &S,
    mkv: &Matroska,
    number: u64,
    anchor: i64,
    limits: &Limits,
) -> Result<Vec<Block>, Error> {
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let ns = |ticks: i64| ticks.saturating_mul(scale);
    let most = Limits {
        max_allocation: limits.max_allocation.saturating_mul(TRACK_ALLOCATIONS),
        ..*limits
    };
    let mut held = 0_u64;
    let mut blocks = Vec::new();
    pieria_mkv::each_frame(file, mkv, &[number], None, limits, |frame| {
        // Each block also takes its place in the list.
        held = held.saturating_add(frame.data.len() as u64 + size_of::<Block>() as u64);
        most.allocation(held, 0)?;
        limits.elements(blocks.len() as u64 + 1, 0)?;
        let duration = frame
            .duration
            .map(|d| ns(i64::try_from(d).unwrap_or(i64::MAX)));
        blocks.push((
            ns(frame.timestamp).saturating_sub(anchor),
            duration,
            frame.data,
        ));
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(blocks)
}

/// A text track's subtitles from its blocks, each lasting as [`pieria_subs::durations`] says.
fn text(
    codec_id: &str,
    private: &[u8],
    blocks: &[Block],
    default: Option<i64>,
    limits: &Limits,
) -> Result<Subtitles, Error> {
    let times: Vec<(i64, Option<i64>)> = blocks.iter().map(|(at, d, _)| (*at, *d)).collect();
    let durations = pieria_subs::durations(&times, default);
    let blocks = blocks
        .iter()
        .zip(durations)
        .map(|((start_ns, _, data), duration_ns)| pieria_subs::Block {
            start_ns: *start_ns,
            duration_ns,
            data,
        });
    pieria_subs::from_matroska(codec_id, private, blocks, limits)
}

/// The fonts attached to the file, as `pieria fonts` picks them, read in turn while they fit
/// in `room` (fonts, bytes): those that don't, that can't be read within `limits`, or that
/// don't start as a font file does are left out, as fonts from a file are untrusted.
fn fonts<S: Source + ?Sized>(
    file: &S,
    mkv: &Matroska,
    (mut count, mut bytes): (usize, u64),
    limits: &Limits,
) -> Vec<Arc<Vec<u8>>> {
    let listed = mkv
        .attachments
        .iter()
        .enumerate()
        .map(|(i, a)| (i, a.name.as_str(), a.media_type.as_str(), a.size));
    let mut fonts = Vec::new();
    for font in pieria_subs::fonts::fonts(listed) {
        let Some(attachment) = mkv.attachments.get(font.index) else {
            continue;
        };
        if count == 0 || attachment.size > bytes {
            continue;
        }
        let Ok(data) = pieria_mkv::read_attachment(file, attachment, limits) else {
            continue;
        };
        if is_font(&data) {
            count -= 1;
            bytes = bytes.saturating_sub(data.len() as u64);
            fonts.push(Arc::new(data));
        }
    }
    fonts
}

#[cfg(test)]
mod tests;
