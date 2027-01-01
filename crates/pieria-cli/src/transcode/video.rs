//! `pieria transcode`'s video, read and decoded: the video stream's frames read from the file on
//! a thread of their own (from the keyframe the first segment starts at or after, where it
//! isn't the first), handed to a Vulkan Video decoder as its elementary stream, processed on
//! the GPU as `gpu-decode` processes pictures, and each picture put out handed on with its time
//! and the segment it falls in.
//!
//! A picture's time is its frame's presentation time in the file: the decoder is told the
//! number of each frame whose units it's given, and each picture reports the frame it came
//! from, as for burning subtitles in (`gpu_decode::container`). VC-1 through NVDEC is timed
//! by place instead: its pictures report the frame at their place in output order, and take
//! that place among the frames' times sorted, as Matroska may store VC-1's decoding times
//! ([`super::vc1::delayed`]).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::ops::ControlFlow;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_core::pipeline::{self, Batch, Drain};
use pieria_gpu::decode::{Codec, Frame};
use pieria_remux::{Elementary, File, Packet, Start, Tracks, each_packet, whole};

use super::placement::DecodedOn;
use super::shapes::{Shape, Shapes};
use super::vc1::Watch;
use crate::cut::Cut;
use crate::gpu_decode::burn::{Script, Times};
use crate::gpu_decode::container::Presented;
use crate::gpu_decode::decoder::{Decoder, Following};
use crate::gpu_decode::process::{Container, Wanted};
use crate::gpu_decode::run;
use crate::{Failure, failure};

/// Frames handed from the reading thread at a time, and the bytes that end a batch sooner.
const BATCH_FRAMES: usize = 8;
const BATCH_BYTES: usize = 1 << 20;

/// Where segments start, and which one each picture falls in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cuts {
    /// Each segment's start, in nanoseconds on the file's timeline.
    starts: Vec<i64>,
    /// The segment the last picture fell in.
    current: usize,
    /// Whether a picture has fallen in one.
    started: bool,
    /// For a whole file: a segment starts at the first picture this long after the last
    /// segment's first, whatever the starts say (none are given).
    every: Option<(i64, i64)>,
    /// For a whole file: the times it shows, if its edit list cuts any off ([`shown`]).
    shown: Option<(i64, i64)>,
}

impl Cuts {
    /// Segments starting at `starts`, from segment `from` on.
    pub(crate) fn new(starts: Vec<i64>, from: usize) -> Self {
        Self {
            starts,
            current: from,
            started: false,
            every: None,
            shown: None,
        }
    }

    /// Segments for a whole file: the first at the first picture, each next one at the first
    /// picture `interval_ns` or more after the last one's first. A long still picture or a
    /// gap leaves no segment empty, and how long the file says it lasts doesn't matter.
    pub(crate) fn every(interval_ns: i64) -> Self {
        Self {
            starts: Vec::new(),
            current: 0,
            started: false,
            every: Some((interval_ns, 0)),
            shown: None,
        }
    }

    /// The same, with the pictures of a whole file outside `shown` left out: from its first time up
    /// to its second. Segments given starts keep theirs, which the host made its playlist from.
    pub(crate) fn within(self, shown: Option<(i64, i64)>) -> Self {
        Self { shown, ..self }
    }

    /// The segment a picture shown at `ns` falls in: the last that starts at or before it, and
    /// never one before the last picture's. None for a picture before the first segment's
    /// start that comes before any picture placed, or one a whole file doesn't show: those are left
    /// out.
    pub(crate) fn place(&mut self, ns: i64) -> Option<usize> {
        if let Some((interval, since)) = self.every.as_mut() {
            if self.shown.is_some_and(|(from, to)| ns < from || ns >= to) {
                return None;
            }
            if !self.started {
                (self.started, *since) = (true, ns);
            } else if ns.saturating_sub(*since) >= *interval {
                self.current += 1;
                *since = ns;
            }
            return Some(self.current);
        }
        let first = self.starts.get(self.current).copied().unwrap_or(i64::MAX);
        if !self.started && ns < first {
            return None;
        }
        self.started = true;
        let later = self
            .starts
            .iter()
            .skip(self.current + 1)
            .take_while(|&&s| s <= ns)
            .count();
        self.current += later;
        Some(self.current)
    }
}

/// When an MP4 file shows what the edit list of its track `id` keeps, in nanoseconds: from the start
/// of the first edit with media up to its end, as `pieria-audio` decodes sound. The media outside
/// it, such as what comes between a keyframe and where a file was cut without encoding, isn't to be
/// shown. None without one.
pub(crate) fn shown(file: &File<'_>, id: u64) -> Option<(i64, i64)> {
    let File::Mp4(movie) = file else {
        return None;
    };
    let track = movie.tracks.iter().find(|t| u64::from(t.id) == id)?;
    let edit = track.edits.iter().find(|e| e.media_time.is_some())?;
    let media = i64::try_from(edit.media_time?).ok()?;
    let from = (pieria_remux::edit_shift(movie, track).ok()?).saturating_add(media);
    let ticks = u128::from(edit.duration) * u128::from(track.timescale)
        / u128::from(movie.timescale.max(1));
    let tick = (1, u64::from(track.timescale));
    let to = match i64::try_from(ticks) {
        // Written before its length was known (`docs/observations/mp4-fragments.md`).
        Ok(0) if movie.fragmented => i64::MAX,
        Ok(ticks) => nanoseconds(from.saturating_add(ticks), tick),
        Err(_) => i64::MAX,
    };
    Some((nanoseconds(from, tick), to))
}

/// The video stream to decode, read from `file`.
pub(crate) struct Input<'a> {
    pub(crate) source: super::Media<'a>,
    pub(crate) file: &'a File<'a>,
    pub(crate) stream: &'a pieria_probe::Stream,
    pub(crate) codec: Codec,
    pub(crate) tracks: Tracks,
    /// The keyframe reading starts at, if not the file's start.
    pub(crate) start: Option<Start>,
}

impl Input<'_> {
    /// What the decoder is told beside the stream ([`Container::for_stream`]).
    pub(crate) fn container(&self) -> Container {
        Container::for_stream(self.file, self.stream, self.codec)
    }

    /// The colour the container itself describes for the stream, which VP9's headers need
    /// beside them.
    pub(crate) fn colour(&self) -> Option<pieria_probe::Colour> {
        Container::of(self.file, self.stream.id).colour
    }
}

/// What processing and burn-in the pictures get.
pub(crate) struct Processing<'a> {
    pub(crate) wanted: &'a Wanted,
    pub(crate) script: Option<&'a Script>,
    /// What hears of each picture's shape in the source, where that's known, just before the
    /// picture is handed on.
    pub(crate) seen: Option<&'a dyn Fn(Option<Shape>)>,
}

/// Where each picture goes, with its time in nanoseconds on the file's timeline.
pub(crate) type Out<'a> = dyn FnMut(&Frame<'_>, i64) -> io::Result<()> + 'a;

/// What hears of the device decoding, once its session is open.
pub(crate) type OnDevice<'a> = dyn FnMut(DecodedOn) + 'a;

/// A decoder whose device is told once it's known: after the unit that opened its session.
struct Watched<'f, 'd, 'g> {
    following: Following<'d, 'g>,
    on_device: &'f mut OnDevice<'f>,
    told: bool,
}

impl Watched<'_, '_, '_> {
    fn tell(&mut self) {
        if self.told {
            return;
        }
        let decoder = self.following.decoder();
        if let Some(name) = decoder.device_name() {
            let on = DecodedOn {
                api: decoder.api(),
                name: name.to_owned(),
                index: decoder.device_index(),
            };
            (self.on_device)(on);
            self.told = true;
        }
    }
}

impl run::Backend for Watched<'_, '_, '_> {
    fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), run::Stopped> {
        self.following.push(unit, sink)?;
        self.tell();
        Ok(())
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), run::Stopped> {
        self.tell();
        self.following.finish(sink)
    }
}

/// Where a decoder hands its pictures.
type Sink<'a> = dyn FnMut(&Frame<'_>) -> io::Result<()> + 'a;

/// [`decode_to`] the file's end, a file cut short failing.
#[cfg(test)]
pub(crate) fn decode<'f>(
    input: &Input<'_>,
    decoder: &mut Decoder<'_>,
    processing: &Processing<'_>,
    to: (&mut Out<'_>, &'f mut OnDevice<'f>),
) -> Result<u64, Failure> {
    decode_to(None, input, decoder, processing, to)
}

/// Decodes `input` with `decoder`, processed as `processing` says, handing each picture to
/// `out`; gives the pictures put out. A file cut short is decoded as far as it goes where `cut`
/// is there to note it, and fails otherwise.
pub(crate) fn decode_to<'f>(
    cut: Option<&Cut>,
    input: &Input<'_>,
    decoder: &mut Decoder<'_>,
    processing: &Processing<'_>,
    (out, on_device): (&mut Out<'_>, &'f mut OnDevice<'f>),
) -> Result<u64, Failure> {
    let limits = Limits::default();
    let elementary = Elementary::read(input.source, input.file, input.stream, &limits);
    let elementary = elementary.map_err(failure)?;
    let tick = elementary.tick();
    let (times, undecided) = times(decoder, tick, &|| super::vc1::delayed(input, &limits))?;
    let presented = Rc::new(RefCell::new(times));
    let shown_at = Rc::clone(&presented);
    decoder.set_times(Box::new(move |tag| {
        let pts = shown_at.borrow().pts(tag?)?;
        Some(nanoseconds(pts, tick))
    }));
    let by_container = super::aspect::by_container(input.file, input.stream.id);
    let mut shapes = Shapes::new(input.codec, !by_container);
    shapes.read(0, elementary.config());
    let shapes = RefCell::new(shapes);
    let batch = Batch {
        items: BATCH_FRAMES,
        bytes: BATCH_BYTES,
        weigh: |p: &Packet| p.data.len(),
    };
    let read = |feed: &mut pipeline::Feed<'_, Packet>| {
        let mut stopped = false;
        let ended = each_packet(
            input.source,
            input.file,
            &input.tracks,
            input.start,
            &limits,
            |packet| {
                Ok(if feed.send(packet) {
                    ControlFlow::Continue(())
                } else {
                    stopped = true;
                    ControlFlow::Break(())
                })
            },
        );
        match cut {
            Some(cut) => cut.ends(input.source, input.file, ended, &limits),
            None if stopped => ended,
            None => ended.and_then(|()| whole(input.source, input.file, &limits)),
        }
    };
    pipeline::read_ahead(batch, read, |packets| {
        let mut units = Units {
            elementary: &elementary,
            pending: elementary.config().iter().cloned().collect(),
            presented: &presented,
            shapes: &shapes,
            watch: undecided
                .then(|| Watch::new(elementary.config(), &limits))
                .flatten(),
        };
        let times = Some(Times::Container(presented.clone()));
        let following = Following::new(
            decoder,
            processing.wanted,
            input.codec,
            processing.script,
            times,
            &input.container(),
        );
        let mut watched = Watched {
            following,
            on_device,
            told: false,
        };
        let mut timed = Timed::new(input.file);
        let mut sink = |frame: &Frame<'_>| {
            timed.once(frame.tag)?;
            let ns = frame
                .tag
                .and_then(|tag| presented.borrow().pts(tag))
                .map(|pts| nanoseconds(pts, tick))
                .ok_or_else(|| io::Error::other("a picture of no frame read"))?;
            let ns = timed.rising(ns)?;
            if let Some(seen) = processing.seen {
                seen(shapes.borrow().of(frame.tag));
            }
            out(frame, ns)
        };
        let mut next = || units.next(packets);
        let first = next()?;
        let fed = run::feed(&mut watched, first, &mut next, 0, &mut sink);
        fed.map_err(|s| timed.refused().unwrap_or(s.failure))
    })
    .map_err(failure)?
}

/// Sees that a transport or program stream's times place its pictures, and stops the run (status 4) where
/// they don't: at a second picture of one packet, as a PES packet may hold several and give a
/// time for the first alone, and where the clock starts again, as where recordings are joined.
/// Neither's time is worked out, and `pieria keyframes`, which segments are cut by, gives the times as
/// stored. An index gives every frame of the other files its time.
///
/// A picture or two may come out after ones shown later without the clock starting again: where a
/// picture's header was lost, the one held back for it comes out late. Those are placed after the
/// one before them, so that times never fall.
struct Timed {
    /// The frames the last pictures came from; none kept for other files.
    recent: Option<VecDeque<u64>>,
    /// The latest time a picture had, the one the last picture was given, and how far that was
    /// from the one before it.
    latest: Option<i64>,
    given: i64,
    step: i64,
    /// How many pictures in a row had an earlier one.
    behind: usize,
    refused: Option<&'static str>,
}

/// The pictures remembered: more than a decoder holds back, so more than may lie between two
/// pictures of one packet.
const RECENT: usize = 64;

/// The most pictures in a row placed after the one before them, more than one lost packet makes
/// late, and how far behind it they may be: the clock started again past either.
const BEHIND: usize = 3;
const BEHIND_NS: i64 = 2_000_000_000;

impl Timed {
    fn new(file: &File<'_>) -> Self {
        Self {
            recent: super::reading::clocked(file).then(VecDeque::new),
            latest: None,
            given: 0,
            step: 0,
            behind: 0,
            refused: None,
        }
    }

    /// Notes a picture of the frame numbered `tag`.
    fn once(&mut self, tag: Option<u64>) -> io::Result<()> {
        let (Some(recent), Some(tag)) = (self.recent.as_mut(), tag) else {
            return Ok(());
        };
        if recent.contains(&tag) {
            return self.refuse(
                "a transport stream with several pictures to a packet, all but one untimed",
            );
        }
        if recent.len() == RECENT {
            recent.pop_front();
        }
        recent.push_back(tag);
        Ok(())
    }

    /// Notes when the picture is shown, in nanoseconds, and gives the time it's placed at.
    fn rising(&mut self, ns: i64) -> io::Result<i64> {
        let Some(latest) = self.latest.filter(|_| self.recent.is_some()) else {
            (self.latest, self.given) = (Some(ns), ns);
            return Ok(ns);
        };
        self.behind = if ns > latest { 0 } else { self.behind + 1 };
        if self.behind > BEHIND || latest.saturating_sub(ns) > BEHIND_NS {
            return self.refuse("a file whose clock jumps back").map(|()| ns);
        }
        // Half a picture on, so that the times after it are caught up with.
        let at = if ns > self.given {
            self.step = ns - self.given;
            ns
        } else {
            self.given.saturating_add((self.step / 2).max(1))
        };
        (self.latest, self.given) = (Some(latest.max(ns)), at);
        Ok(at)
    }

    fn refuse(&mut self, what: &'static str) -> io::Result<()> {
        self.refused = Some(what);
        Err(io::Error::other(what))
    }

    /// Why the run stopped, if for this.
    fn refused(&self) -> Option<Failure> {
        self.refused.map(|what| Failure::new(4, what))
    }
}

/// The pictures' times for `decoder`, from timestamps of `tick` seconds each: each picture its
/// frame's, or for a decoder that tags pictures by place (NVDEC's VC-1), the time at its
/// place, one place on where `delayed` says the timestamps are decoding times a frame ahead
/// ([`super::vc1::delayed`]); it is asked only for such a decoder. Also whether such a
/// decoder's timestamps are still undecided: they are then taken as the pictures' own times,
/// and watched as the frames are read ([`Watch`]).
pub(crate) fn times(
    decoder: &mut Decoder<'_>,
    tick: (u64, u64),
    delayed: &dyn Fn() -> Result<Option<bool>, Failure>,
) -> Result<(Presented, bool), Failure> {
    let mut presented = Presented::new(tick);
    if !decoder.tag_by_place() {
        return Ok((presented, false));
    }
    let said = delayed()?;
    presented.by_place(said.unwrap_or(false));
    Ok((presented, said.is_none()))
}

/// Ticks of `tick` seconds each (a fraction) in nanoseconds, rounded to the nearest.
pub(crate) fn nanoseconds(ticks: i64, (num, den): (u64, u64)) -> i64 {
    let scaled = i128::from(ticks) * i128::from(num) * 1_000_000_000;
    let den = i128::from(den.max(1));
    let rounded = (scaled + scaled.signum() * den / 2) / den;
    i64::try_from(rounded).unwrap_or(0)
}

/// The units of the frames read, handed on one at a time, each frame's time noted as it's
/// read.
struct Units<'e> {
    elementary: &'e Elementary,
    /// Units of the frame being handed on.
    pending: VecDeque<Vec<u8>>,
    presented: &'e RefCell<Presented>,
    shapes: &'e RefCell<Shapes>,
    /// What reads the frames for what their timestamps are, until they say.
    watch: Option<Watch>,
}

impl Units<'_> {
    /// The next unit, reading the next video frame when the last one's are handed on; None at
    /// the end of the frames.
    fn next(&mut self, packets: &mut Drain<Packet>) -> Result<Option<Vec<u8>>, Failure> {
        loop {
            if let Some(unit) = self.pending.pop_front() {
                return Ok(Some(unit));
            }
            let Some(packet) = packets.next() else {
                return Ok(None);
            };
            let packet = packet.map_err(failure)?;
            let number = self.presented.borrow_mut().read(packet.pts);
            let units = self.elementary.units(&packet.data).map_err(failure)?;
            self.shapes.borrow_mut().read(number, &units);
            let read = (units.as_slice(), packet.pts);
            super::vc1::watched(&mut self.watch, read, &mut self.presented.borrow_mut());
            if let [unit] = units.as_slice()
                && unit.len() == packet.data.len()
            {
                // A frame that is one unit (AV1's) is handed on as read.
                self.pending.push_back(packet.data);
            } else {
                self.pending.extend(units.iter().map(|u| u.to_vec()));
                packets.give(packet.data);
            }
        }
    }
}

#[cfg(test)]
mod tests;
