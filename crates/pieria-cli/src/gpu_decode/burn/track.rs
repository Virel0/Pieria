//! Subtitles to burn in from a track of a Matroska or WebM file (`--subtitles FILE
//! [--subtitle-stream N]`): a text track (`S_TEXT/ASS`, `S_TEXT/SSA`, `S_TEXT/UTF8`, WebVTT)
//! read whole as `pieria-subs` reads it, its script from the CodecPrivate; or a picture track
//! (`S_HDMV/PGS`, `S_VOBSUB`, `S_DVBSUB`) held as stored and decoded as it shows
//! ([`super::pictures`]). The fonts attached to the file are offered to the renderer too.
//!
//! Times are moved onto the pictures' timeline: the video track's first picture put out is
//! time zero, as the decoded stream's first picture is; a file without a video track keeps its
//! own times. A file with more than one video track needs `--video-stream N` to say which. A text block without a BlockDuration lasts
//! as RFC 9559 says ([`pieria_subs::durations`]); a picture packet without one has the track's
//! DefaultDuration, or none, so the picture lasts until the next.

use std::fs::File;
use std::ops::ControlFlow;
use std::sync::Arc;

use pieria_core::{Error, Limits, Source};
use pieria_headers::hevc::{Skipping, nal_header};
use pieria_mkv::Matroska;
use pieria_probe::{Container, Details, Report, Stream};
use pieria_subs::Subtitles;
use pieria_subs::styles::{YcbcrMatrix, ycbcr_matrix};

use super::pictures::{Held, Track};
use super::{Kind, Streams, is_font};
use crate::pictures::Decoder;
use crate::{Failure, failure};

/// The most frames a decoder holds back to put pictures in display order (H.264's and H.265's
/// largest reordering); the first picture shown is the earliest of the first this many.
const REORDERED: usize = 16;

/// The most frames of a video track read to find its first picture put out: a stream cut
/// mid-GOP, before its first IRAP picture, has at most a GOP's worth before it, and GOPs run to
/// a few hundred frames.
const MOST_AHEAD: usize = 1024;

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

/// The subtitle stream `streams` name in the probe's report of `file` (by default the first
/// Pieria burns in), timed from the video stream they name (by default the file's only one),
/// within `limits`, with at most `room` more fonts and bytes of fonts taken from its
/// attachments.
pub(super) fn read(
    file: &File,
    streams: Streams,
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
    let mkv = pieria_mkv::read(file, limits).map_err(failure)?;
    let track_of = |s: &Stream| mkv.tracks.iter().find(|t| t.number == s.id);
    let is_subtitle = |s: &&Stream| matches!(s.details, Details::Subtitle(_));
    let chosen = match streams.subtitles {
        Some(index) => report.streams.get(index).filter(is_subtitle),
        None => report
            .streams
            .iter()
            .filter(is_subtitle)
            .find(|s| track_of(s).is_some_and(burned)),
    }
    .ok_or(Failure::new(4, "the file has no such subtitle stream"))?;
    let track = track_of(chosen).ok_or(Failure::new(5, "a track the file doesn't have"))?;
    let anchor = match video(&report, streams.video)?.and_then(track_of) {
        Some(video) => first_picture(file, &mkv, video, limits).map_err(failure)?,
        None => 0,
    };
    let blocks = blocks(file, &mkv, track.number, anchor, limits).map_err(failure)?;
    // The segment's end on the pictures' timeline, where the last text block may run to.
    let end = mkv
        .info
        .duration_ns
        .map(|d| i64::try_from(d).unwrap_or(i64::MAX).saturating_sub(anchor));
    let (kind, ycbcr) = kind(track, blocks, end, limits).map_err(failure)?;
    Ok(Found {
        kind,
        ycbcr,
        fonts: fonts(file, &mkv, room, limits),
    })
}

/// Whether Pieria burns in a track like `track`: text it reads, or pictures it decodes.
fn burned(track: &pieria_mkv::Track) -> bool {
    pieria_subs::reads_matroska(&track.codec_id)
        || Decoder::for_matroska(&track.codec_id, &track.codec_private, Limits::default()).is_some()
}

/// The video stream the decoded stream came from: the one at `wanted` in the report, or the
/// file's only one; none in a file without video. A file with more than one is refused unless
/// one is named, as timing from the wrong one would put every subtitle out by the difference.
fn video(report: &Report, wanted: Option<usize>) -> Result<Option<&Stream>, Failure> {
    let is_video = |s: &&Stream| matches!(s.details, Details::Video(_));
    if let Some(index) = wanted {
        let stream = report.streams.get(index).filter(is_video);
        return stream
            .map(Some)
            .ok_or(Failure::new(4, "the file has no such video stream"));
    }
    let mut videos = report.streams.iter().filter(is_video);
    match (videos.next(), videos.next()) {
        (first, None) => Ok(first),
        _ => Err(Failure::new(
            4,
            "the file has more than one video stream: --video-stream names the one decoded",
        )),
    }
}

/// The subtitles of `track` from its `blocks`, and how their colours are coded: a picture
/// track's packets held as stored, or a text track read whole, its last block running to `end`
/// at most.
fn kind(
    track: &pieria_mkv::Track,
    blocks: Vec<Block>,
    end: Option<i64>,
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
    let timing = (default, end);
    let subtitles = text(
        &track.codec_id,
        &track.codec_private,
        &blocks,
        timing,
        limits,
    )?;
    let ycbcr = subtitles
        .script
        .as_ref()
        .map_or(YcbcrMatrix::Bt601 { full_range: false }, ycbcr_matrix);
    Ok((Kind::Text(Arc::new(subtitles)), ycbcr))
}

/// When `video`'s first picture is shown, in nanoseconds on the file's own timeline: the
/// earliest timestamp among the first [`REORDERED`] frames from the first one a decoder puts
/// out. Of HEVC, pictures before the first IRAP picture and the RASL pictures of one that
/// starts a sequence aren't put out, as `pieria-headers`' decoded picture buffer decides by
/// [`Skipping`]; a stream cut mid-GOP is read on to its first IRAP picture, within
/// [`MOST_AHEAD`] frames. H.264's decoder puts out every picture from the first, recovery
/// point or not, so its first frames count as they come. Refused: frames that can't be read,
/// and a track with no picture put out among its first [`MOST_AHEAD`] frames.
fn first_picture<S: Source + ?Sized>(
    file: &S,
    mkv: &Matroska,
    video: &pieria_mkv::Track,
    limits: &Limits,
) -> Result<i64, Error> {
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let hevc = video.codec_id == "V_MPEGH/ISO/HEVC";
    let length_size = pieria_headers::config::parse_hevc_config(&video.codec_private)
        .map_or(4, |c| c.nal_length_size);
    let mut skipping = Skipping::new();
    let (mut earliest, mut read, mut since): (Option<i64>, usize, usize) = (None, 0, 0);
    let ended = pieria_mkv::each_frame(file, mkv, &[video.number], None, limits, |frame| {
        read += 1;
        if !hevc || shown(&frame.data, length_size, &mut skipping) {
            earliest = Some(earliest.map_or(frame.timestamp, |e| e.min(frame.timestamp)));
        }
        if earliest.is_some() {
            since += 1;
        }
        let done = since >= REORDERED || (earliest.is_none() && read >= MOST_AHEAD);
        Ok(if done {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    });
    or_cut(file, mkv, ended)?;
    earliest
        .map(|t| t.saturating_mul(scale))
        .ok_or(Error::Unsupported {
            at: 0,
            what: "a video track with no picture put out among its first 1,024 frames",
        })
}

/// Whether an HEVC frame of NAL units each after its `length_size`-byte length is put out:
/// it holds a slice of the base layer, and `skipping` doesn't skip it.
fn shown(frame: &[u8], length_size: u8, skipping: &mut Skipping) -> bool {
    let Ok(units) = pieria_headers::nal::length_prefixed(frame, length_size) else {
        return false;
    };
    let slice = units
        .iter()
        .filter_map(|u| nal_header(u).ok())
        .find(|h| h.is_slice() && h.nuh_layer_id == 0);
    let Some(header) = slice else {
        return false;
    };
    let put_out = !skipping.skips(header);
    if put_out {
        skipping.begun();
    }
    put_out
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
    let ended = pieria_mkv::each_frame(file, mkv, &[number], None, limits, |frame| {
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
    });
    or_cut(file, mkv, ended)?;
    Ok(blocks)
}

/// How reading a track `ended`: a file cut short has the subtitles before the cut. A job that
/// writes one whole file refuses it itself.
fn or_cut<S: Source + ?Sized>(
    file: &S,
    mkv: &Matroska,
    ended: Result<(), Error>,
) -> Result<(), Error> {
    match mkv.cut_short(file, &ended) {
        Some(_) => Ok(()),
        None => ended,
    }
}

/// A text track's subtitles from its blocks, each lasting as [`pieria_subs::durations`] says
/// with the track's DefaultDuration and the segment's end.
fn text(
    codec_id: &str,
    private: &[u8],
    blocks: &[Block],
    (default, end): (Option<i64>, Option<i64>),
    limits: &Limits,
) -> Result<Subtitles, Error> {
    let times: Vec<(i64, Option<i64>)> = blocks.iter().map(|(at, d, _)| (*at, *d)).collect();
    let durations = pieria_subs::durations(&times, default, end);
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
