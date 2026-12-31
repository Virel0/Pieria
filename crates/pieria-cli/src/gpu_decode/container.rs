//! Video read from a Matroska, WebM, MP4, QuickTime or ASF file for `pieria gpu-decode`: its video
//! stream `--video-stream N` names (by its place in `pieria probe`'s report), or its first,
//! handed to the decoder as the elementary stream it holds ([`pieria_remux::Elementary`]), read
//! on a thread of its own a frame at a time while the decoder works.
//!
//! Each picture's time, for burning subtitles in, comes from the file's timestamps
//! ([`Presented`]): each frame read is numbered, the decoder is told the number of the frame
//! whose units it's given (`set_tag`), and each picture it puts out reports the number of the
//! frame it came from, whose presentation time it takes, less the first picture's. A frame the
//! decoder makes no picture of (one it can't read, a RASL picture it leaves out, one not to be
//! put out) leaves the times of the others as they are.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Read;
use std::ops::ControlFlow;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_core::pipeline::{self, Batch};
use pieria_gpu::decode::{Codec, DecodeError};
use pieria_probe::{Container, Details, Stream};
use pieria_remux::{Elementary, VideoFrame, each_video_frame};

use super::burn::time;
use super::process;
use crate::{Failure, failure, open};

/// The frames handed from the reading thread at a time, and the bytes that end a batch sooner.
const BATCH_FRAMES: usize = 8;
const BATCH_BYTES: usize = 1 << 20;

/// The most frames whose times are held for their pictures: decoders hold back at most 16
/// pictures to reorder them, and a few more on their way out.
const MOST_HELD: usize = 1024;

/// The video stream of a file that holds one, as chosen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chosen {
    /// Its place in the probe's report.
    pub(crate) index: usize,
    pub(crate) stream: Stream,
    pub(crate) codec: Codec,
    /// What the decoder is told beside it: for VP9, what the container says, which its frames
    /// leave out; for the others, the probe's colour.
    pub(crate) container: process::Container,
    kind: Kind,
}

/// The kinds of container video is read from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Matroska,
    Mp4,
    Asf,
}

/// How many of a file's first bytes tell its container.
const HEAD: u64 = 16;

/// Whether a file starting with `head` is Matroska (EBML's magic number), ASF or MP4 (an atom type
/// MP4 and QuickTime files start with, after its size).
fn is_container(head: &[u8]) -> bool {
    pieria_asf::is_asf(head)
        || head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
        || head.get(4..8).is_some_and(|kind| {
            matches!(
                kind,
                b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"pnot"
            )
        })
}

/// Whether the file named `name` starts as a Matroska, MP4 or ASF file does; false for one that
/// can't be read.
pub(crate) fn sniffed(name: &OsString) -> bool {
    let mut head = Vec::new();
    std::fs::File::open(name)
        .and_then(|f| f.take(HEAD).read_to_end(&mut head))
        .is_ok_and(|_| is_container(&head))
}

/// The video stream of the file named `name`, if it's a Matroska, WebM, MP4, QuickTime or ASF file:
/// the one at `wanted` in the probe's report, or the first. None for any other input, which is
/// read as an elementary stream. Refused (status 4): a stream that isn't video, a file without
/// video, and video other than H.264, H.265, AV1, VC-1 or VP9.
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
    let kind = match report.container {
        Container::Matroska | Container::WebM => Kind::Matroska,
        Container::Mp4 | Container::QuickTime => Kind::Mp4,
        Container::Asf => Kind::Asf,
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
        "gpu-decode decodes H.264, H.265, AV1, VC-1, VP8 and VP9 video",
    ))?;
    // The probe's colour for VP9 is its frames' with the container's beside it: VP9's own
    // readers take the container's alone, as they read the frames themselves. VC-1's is the
    // probe's reading of its sequence header.
    let container = if codec == Codec::Vp9 {
        own(&file, kind, stream.id, limits)?
    } else {
        process::Container::described(&stream)
    };
    Ok(Some(Chosen {
        index,
        stream,
        codec,
        container,
        kind,
    }))
}

/// What the container of `file`, of `kind`, says of track `id` beside its frames.
fn own(
    file: &std::fs::File,
    kind: Kind,
    id: u64,
    limits: &Limits,
) -> Result<process::Container, Failure> {
    Ok(match kind {
        Kind::Matroska => {
            let mkv = pieria_mkv::read(file, limits).map_err(failure)?;
            process::Container::of(&pieria_remux::File::Matroska(&mkv), id)
        }
        Kind::Mp4 => {
            let movie = pieria_mp4::read(file, limits).map_err(failure)?;
            process::Container::of(&pieria_remux::File::Mp4(&movie), id)
        }
        // It says nothing.
        Kind::Asf => process::Container::default(),
    })
}

/// The decoder's codec for video the probe names `codec`, if there's one.
fn decoded(codec: &pieria_probe::Codec) -> Option<Codec> {
    match codec {
        pieria_probe::Codec::H264 => Some(Codec::H264),
        pieria_probe::Codec::Hevc => Some(Codec::H265),
        pieria_probe::Codec::Av1 => Some(Codec::Av1),
        pieria_probe::Codec::Vc1 => Some(Codec::Vc1),
        pieria_probe::Codec::Vp8 => Some(Codec::Vp8),
        pieria_probe::Codec::Vp9 => Some(Codec::Vp9),
        _ => None,
    }
}

/// The pictures' times from the file's timestamps, as the decoder puts them out.
#[derive(Debug)]
pub(crate) struct Presented {
    /// The seconds of one tick of the timestamps, as a fraction.
    tick: (u64, u64),
    /// The presentation times of the last frames read, oldest first, the first of them
    /// numbered `base`, and whether a picture came out of each.
    frames: VecDeque<(i64, bool)>,
    base: u64,
    /// The number of the frame whose units are being handed on.
    current: Option<u64>,
    /// The first picture's presentation time.
    first: Option<i64>,
    /// The last picture's time, in nanoseconds.
    last: i64,
    /// Whether a tag names a place among the frames' times sorted ([`Presented::by_place`]),
    /// and then how many places later its time stands.
    placed: Option<usize>,
}

impl Presented {
    pub(crate) fn new(tick: (u64, u64)) -> Self {
        Self {
            tick,
            frames: VecDeque::new(),
            base: 0,
            current: None,
            first: None,
            last: 0,
            placed: None,
        }
    }

    /// Takes each tag as a place from now on: the time of the picture tagged n is the n-th
    /// smallest of the frames' times, not the n-th frame's, or with `delayed` the one after
    /// it. A decoder that tags each picture with the frame at its place in output order
    /// (VC-1's) thus gets each picture's time from either kind of timestamp. Presentation
    /// times are the pictures' times in another order. Decoding times that run a frame ahead
    /// of them, as a stream whose anchors wait for their B pictures is stored (`delayed`), are
    /// the pictures' times one place on: a picture is shown when the frame after its place is
    /// decoded.
    pub(crate) fn by_place(&mut self, delayed: bool) {
        self.placed = Some(usize::from(delayed));
    }

    /// The time of the frame held at `at`: its own, or by place the `at`-th smallest held,
    /// counted on by the delay. A place past the last frame read, the last picture's at the
    /// stream's end, runs on from the last time by the last interval. Frames no longer held
    /// came before in both orders, as a frame moves a few places at most.
    fn stamp(&self, at: usize) -> Option<i64> {
        let Some(delay) = self.placed else {
            return self.frames.get(at).map(|&(pts, _)| pts);
        };
        let mut times: Vec<i64> = self.frames.iter().map(|&(pts, _)| pts).collect();
        if at >= times.len() {
            return None;
        }
        times.sort_unstable();
        let last = times.last().copied()?;
        let interval = times
            .iter()
            .rev()
            .nth(1)
            .map_or(0, |before| last.saturating_sub(*before));
        Some(match times.get(at + delay) {
            Some(&time) => time,
            None => last.saturating_add(interval),
        })
    }

    /// Notes a frame read, shown at `pts`, whose units are handed on next; gives its number.
    pub(crate) fn read(&mut self, pts: i64) -> u64 {
        let tag = self.base.saturating_add(self.frames.len() as u64);
        self.frames.push_back((pts, false));
        if self.frames.len() > MOST_HELD {
            self.frames.pop_front();
            self.base = self.base.saturating_add(1);
        }
        self.current = Some(tag);
        tag
    }

    /// The number of the frame whose units are being handed on, if one is.
    pub(crate) fn current(&self) -> Option<u64> {
        self.current
    }

    /// The presentation time, in the file's ticks, of the frame numbered `tag`, if it's among
    /// those still held; unlike [`Presented::of`], it notes nothing.
    pub(crate) fn pts(&self, tag: u64) -> Option<i64> {
        let at = usize::try_from(tag.checked_sub(self.base)?).ok()?;
        self.stamp(at)
    }

    /// The time, in nanoseconds from the first picture's, of a picture of the frame numbered
    /// `tag`: its presentation time. A picture of no frame read (a frame a decoder inferred)
    /// is held at the last picture's time, and one shown before the first at 0. Refused: a
    /// second picture of one frame, and a picture of a frame read more than [`MOST_HELD`]
    /// frames before the last.
    pub(crate) fn of(&mut self, tag: Option<u64>) -> Result<i64, DecodeError> {
        let Some(tag) = tag else {
            return Ok(self.last);
        };
        let at = usize::try_from(tag.wrapping_sub(self.base))
            .ok()
            .filter(|_| tag >= self.base);
        let stamp = at.and_then(|i| self.stamp(i));
        let held = at.and_then(|i| self.frames.get_mut(i)).zip(stamp);
        let Some(((_, shown), pts)) = held else {
            return Err(DecodeError::Unsupported(
                "a picture of a frame read too long before it".to_owned(),
            ));
        };
        if std::mem::replace(shown, true) {
            return Err(DecodeError::Unsupported(
                "a frame holding more than one picture".to_owned(),
            ));
        }
        let first = *self.first.get_or_insert(pts);
        let ticks = u64::try_from(pts.saturating_sub(first)).unwrap_or(0);
        self.last = time(ticks, self.tick);
        Ok(self.last)
    }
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
    let (mkv, movie, asf);
    let file = match chosen.kind {
        Kind::Matroska => {
            mkv = pieria_mkv::read(&source, limits).map_err(failure)?;
            pieria_remux::File::Matroska(&mkv)
        }
        Kind::Mp4 => {
            movie = pieria_mp4::read(&source, limits).map_err(failure)?;
            pieria_remux::File::Mp4(&movie)
        }
        Kind::Asf => {
            asf = pieria_asf::read(&source, limits).map_err(failure)?;
            pieria_remux::File::Asf(&asf)
        }
    };
    let elementary = Elementary::read(&source, &file, &chosen.stream, limits).map_err(failure)?;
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
            if let Some(presented) = &self.presented {
                presented.borrow_mut().read(frame.pts);
            }
            let units = self.elementary.units(&frame.data).map_err(failure)?;
            if let [unit] = units.as_slice()
                && unit.len() == frame.data.len()
            {
                // A frame that is one unit (AV1's) is handed on as read.
                self.pending.push_back(frame.data);
            } else {
                self.pending.extend(units.iter().map(|u| u.to_vec()));
                frames.give(frame.data);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
