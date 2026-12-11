//! Video read from a Matroska, WebM, MP4 or QuickTime file for `pieria gpu-decode`: its video
//! stream `--video-stream N` names (by its place in `pieria probe`'s report), or its first,
//! handed to the decoder as the elementary stream it holds ([`pieria_remux::Elementary`]), read
//! on a thread of its own a frame at a time while the decoder works.
//!
//! Each picture's time, for burning subtitles in, comes from the file's timestamps
//! ([`Presented`]): the pictures come out in presentation order, so each takes the earliest
//! presentation time among the frames read whose pictures haven't come out yet, less the first
//! picture's. Of HEVC, frames a decoder doesn't put out (the RASL pictures of an IRAP picture
//! that starts the stream, and pictures before the first IRAP picture) are passed over, as the
//! decoder's own picture buffer passes over them ([`put_out`]).

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::ffi::OsString;
use std::io::Read;
use std::ops::ControlFlow;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_core::pipeline::{self, Batch};
use pieria_gpu::decode::{Codec, DecodeError};
use pieria_headers::hevc::{Skipping, nal_header};
use pieria_probe::{Container, Details, Stream};
use pieria_remux::{Elementary, VideoFrame, each_video_frame};

use super::burn::time;
use crate::{Failure, failure, open};

/// The frames handed from the reading thread at a time, and the bytes that end a batch sooner.
const BATCH_FRAMES: usize = 8;
const BATCH_BYTES: usize = 1 << 20;

/// The most frames read whose pictures haven't come out: past it, the earliest is taken as a
/// picture the decoder left out. Decoders hold back at most 16 pictures to reorder them.
const MOST_WAITING: usize = 1024;

/// The video stream of a file that holds one, as chosen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chosen {
    /// Its place in the probe's report.
    pub(crate) index: usize,
    pub(crate) stream: Stream,
    pub(crate) codec: Codec,
    matroska: bool,
}

/// Whether a file starting with `head` is Matroska (EBML's magic number) or MP4 (an atom type
/// MP4 and QuickTime files start with, after its size).
fn is_container(head: &[u8]) -> bool {
    head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
        || head.get(4..8).is_some_and(|kind| {
            matches!(
                kind,
                b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"pnot"
            )
        })
}

/// Whether the file named `name` starts as a Matroska or MP4 file does; false for one that
/// can't be read.
pub(crate) fn sniffed(name: &OsString) -> bool {
    let mut head = Vec::new();
    std::fs::File::open(name)
        .and_then(|f| f.take(8).read_to_end(&mut head))
        .is_ok_and(|_| is_container(&head))
}

/// The video stream of the file named `name`, if it's a Matroska, WebM, MP4 or QuickTime file:
/// the one at `wanted` in the probe's report, or the first. None for any other input, which is
/// read as an elementary stream. Refused (status 4): a stream that isn't video, a file without
/// video, and video other than H.264, H.265 or AV1.
pub(crate) fn choose(
    name: &OsString,
    wanted: Option<usize>,
    limits: &Limits,
) -> Result<Option<Chosen>, Failure> {
    if !sniffed(name) {
        return Ok(None);
    }
    let file = open(name)?;
    let report = pieria_probe::probe(&file, limits).map_err(failure)?;
    let matroska = match report.container {
        Container::Matroska | Container::WebM => true,
        Container::Mp4 | Container::QuickTime => false,
        _ => return Ok(None),
    };
    let is_video = |s: &&Stream| matches!(s.details, Details::Video(_));
    let index = match wanted {
        Some(index) => report.streams.get(index).filter(is_video).map(|_| index),
        None => report.streams.iter().position(|s| is_video(&s)),
    }
    .ok_or(Failure::new(4, "the file has no such video stream"))?;
    let stream = report
        .streams
        .get(index)
        .cloned()
        .ok_or(Failure::new(4, "the file has no such video stream"))?;
    let codec = decoded(&stream.codec).ok_or(Failure::new(
        4,
        "gpu-decode decodes H.264, H.265 and AV1 video",
    ))?;
    Ok(Some(Chosen {
        index,
        stream,
        codec,
        matroska,
    }))
}

/// The decoder's codec for video the probe names `codec`, if there's one.
fn decoded(codec: &pieria_probe::Codec) -> Option<Codec> {
    match codec {
        pieria_probe::Codec::H264 => Some(Codec::H264),
        pieria_probe::Codec::Hevc => Some(Codec::H265),
        pieria_probe::Codec::Av1 => Some(Codec::Av1),
        _ => None,
    }
}

/// The pictures' times from the file's timestamps, as the decoder puts them out.
#[derive(Debug)]
pub(crate) struct Presented {
    /// The seconds of one tick of the timestamps, as a fraction.
    tick: (u64, u64),
    /// Presentation times of the frames read whose pictures haven't come out yet.
    waiting: BinaryHeap<Reverse<i64>>,
    /// The first picture's presentation time.
    first: Option<i64>,
    /// The last picture timed, and its time in nanoseconds.
    last: Option<(u64, i64)>,
}

impl Presented {
    pub(crate) fn new(tick: (u64, u64)) -> Self {
        Self {
            tick,
            waiting: BinaryHeap::new(),
            first: None,
            last: None,
        }
    }

    /// Notes a frame read whose picture will come out, shown at `pts`.
    pub(crate) fn read(&mut self, pts: i64) {
        if self.waiting.len() >= MOST_WAITING {
            self.waiting.pop();
        }
        self.waiting.push(Reverse(pts));
    }

    /// The time of the picture put out `index`-th, in nanoseconds from the first's: the
    /// earliest presentation time waiting. A picture before the first is held at 0.
    pub(crate) fn of(&mut self, index: u64) -> Result<i64, DecodeError> {
        if let Some((last, at)) = self.last
            && last == index
        {
            return Ok(at);
        }
        let Reverse(pts) = self.waiting.pop().ok_or_else(|| {
            DecodeError::Unsupported("a picture with no frame read for it".to_owned())
        })?;
        let first = *self.first.get_or_insert(pts);
        let ticks = u64::try_from(pts.saturating_sub(first)).unwrap_or(0);
        let at = time(ticks, self.tick);
        self.last = Some((index, at));
        Ok(at)
    }
}

/// Whether a decoder puts out the HEVC picture of a frame of `units`: it holds a slice of the
/// base layer, and `skipping` doesn't skip it, as a decoder's picture buffer decides.
pub(crate) fn put_out(units: &[&[u8]], skipping: &mut Skipping) -> bool {
    let slice = units
        .iter()
        .filter_map(|u| nal_header(u).ok())
        .find(|h| h.is_slice() && h.nuh_layer_id == 0);
    let Some(header) = slice else {
        return false;
    };
    let shown = !skipping.skips(header);
    if shown {
        skipping.begun();
    }
    shown
}

/// Reads the next unit for the decoder.
pub(crate) type Next<'a> = dyn FnMut() -> Result<Option<Vec<u8>>, Failure> + 'a;

/// Reads `chosen` from the file named `name` and runs `decode` with what gives its units one
/// at a time, the configuration's first, and, if `timed`, the pictures' times as the frames are
/// read. Frames are read on a thread of their own, a few at a time, within `limits`.
pub(crate) fn read<R>(
    name: &OsString,
    chosen: &Chosen,
    limits: &Limits,
    timed: bool,
    decode: impl FnOnce(&mut Next<'_>, Option<Rc<RefCell<Presented>>>) -> R,
) -> Result<R, Failure> {
    let source = open(name)?;
    let (mkv, movie);
    let file = if chosen.matroska {
        mkv = pieria_mkv::read(&source, limits).map_err(failure)?;
        pieria_remux::File::Matroska(&mkv)
    } else {
        movie = pieria_mp4::read(&source, limits).map_err(failure)?;
        pieria_remux::File::Mp4(&movie)
    };
    let elementary = Elementary::new(&file, &chosen.stream).map_err(failure)?;
    let presented = timed.then(|| Rc::new(RefCell::new(Presented::new(elementary.tick()))));
    let id = chosen.stream.id;
    let batch = Batch {
        items: BATCH_FRAMES,
        bytes: BATCH_BYTES,
        weigh: |f: &VideoFrame| f.data.len(),
    };
    let read = |feed: &mut pipeline::Feed<'_, VideoFrame>| {
        each_video_frame(&source, &file, id, limits, |frame| {
            Ok(if feed.send(frame) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        })
    };
    pipeline::read_ahead(batch, read, |frames| {
        let mut units = Units {
            elementary: &elementary,
            pending: elementary.config().iter().cloned().collect(),
            presented: presented.clone(),
            skipping: Skipping::new(),
        };
        let mut next = || units.next(frames);
        decode(&mut next, presented)
    })
    .map_err(failure)
}

/// The units of the frames read, handed on one at a time.
struct Units<'e> {
    elementary: &'e Elementary,
    /// Units of the frame being handed on.
    pending: VecDeque<Vec<u8>>,
    presented: Option<Rc<RefCell<Presented>>>,
    skipping: Skipping,
}

impl Units<'_> {
    /// The next unit, reading the next frame from `frames` when the last one's are handed on;
    /// None at the end of the frames.
    fn next(
        &mut self,
        frames: &mut pipeline::Drain<VideoFrame>,
    ) -> Result<Option<Vec<u8>>, Failure> {
        loop {
            if let Some(unit) = self.pending.pop_front() {
                return Ok(Some(unit));
            }
            let Some(frame) = frames.next() else {
                return Ok(None);
            };
            let frame = frame.map_err(failure)?;
            let units = self.elementary.units(&frame.data).map_err(failure)?;
            if let Some(presented) = &self.presented
                && (!self.elementary.is_hevc() || put_out(&units, &mut self.skipping))
            {
                presented.borrow_mut().read(frame.pts);
            }
            self.pending.extend(units.into_iter().map(<[u8]>::to_vec));
            frames.give(frame.data);
        }
    }
}

#[cfg(test)]
mod tests;
