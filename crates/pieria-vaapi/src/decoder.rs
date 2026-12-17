//! Decoding through VA-API: [`Decoder`] runs a stream front end's steps on a render node,
//! opening a session on the first node whose driver decodes the stream's format once its first
//! picture comes, and handing on each decoded picture as NV12 or P010 in output order.

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::{Format, Frame, Stats, Step};

use crate::Vaapi;
use crate::error::DecodeError;
use crate::open::open;
use crate::readback::Crop;
use crate::sys::Session;

/// Where decoded pictures go: called with each in output order.
pub(crate) type Sink<'a> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 'a;

/// A stream's front end, which turns its NAL units (AV1's temporal units) into the steps a
/// decoder takes: the same front ends the Vulkan decoders use.
pub(crate) trait FrontEnd {
    /// The codec's picture to decode.
    type Job: Picture;
    /// A front end at a stream's start.
    fn new(limits: &Limits) -> Self;
    /// Takes the next NAL unit or temporal unit, adding the steps it allows.
    fn push(&mut self, unit: &[u8], steps: &mut Vec<Step<Self::Job>>) -> Result<(), DecodeError>;
    /// Ends the stream, adding the steps left.
    fn finish(&mut self, steps: &mut Vec<Step<Self::Job>>) -> Result<(), DecodeError>;
    /// What the stream held besides its pictures.
    fn stats(&self) -> Stats;
    /// Tags the units that follow, as the pictures they bring report it.
    fn set_tag(&mut self, tag: Option<u64>);
}

/// A picture to decode as a session takes it, whatever its codec.
pub(crate) trait Picture {
    /// Its sequence's sizes.
    fn format(&self) -> &Format;
    /// The slot it decodes into.
    fn slot(&self) -> u8;
    /// The VA-API profiles that decode `format`, best first.
    fn profiles(format: &Format) -> Result<&'static [i32], DecodeError>;
    /// Builds its buffers, checking every slot and offset they name, and decodes it; slot `s`
    /// holds a frame filled from another where `filled[s]` is set.
    fn submit(&self, session: &mut Session, filled: &[bool]) -> Result<Submitted, DecodeError>;
    /// Whether a session for another format may be opened in place of the current one at this
    /// picture: it needs no picture decoded before it, nor will any picture after it (a VP9 key
    /// frame, which refreshes every reference slot).
    fn restarts(&self) -> bool {
        false
    }
    /// Whether a session decodes only pictures of the profile it was opened for (VP9's profiles
    /// are separate VA-API profiles).
    fn fixed_profile() -> bool {
        false
    }
    /// The scaling of luma and of colour difference the picture is put out with, if any:
    /// VC-1's range mapping (SMPTE ST 421:2013, clauses 6.2.15 and 6.2.16).
    fn range_map(&self) -> Option<[Option<u8>; 2]> {
        None
    }
}

/// What became of a picture handed to [`Picture::submit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Submitted {
    /// It was handed to the driver.
    Decoded,
    /// It wasn't: none of its slices has slice data, or a list entry has no stored picture to
    /// name. Its slot holds nothing of it, so it isn't put out.
    Dropped,
}

/// Whether a session opened for `session` decodes pictures of format `f`: the same codec, bit
/// depth and layout, a coded size within its pictures', no more slots, and with
/// `fixed_profile` the same profile.
pub(crate) fn fits(session: &Format, f: &Format, fixed_profile: bool) -> bool {
    let s = session;
    let [width, height] = f.coded_extent;
    let [most_width, most_height] = s.coded_extent;
    f.codec == s.codec
        && f.bit_depth == s.bit_depth
        && f.interlaced == s.interlaced
        && width <= most_width
        && height <= most_height
        && f.slots <= s.slots
        && (!fixed_profile || f.profile_idc == s.profile_idc)
}

/// A decoder: a stream's front end, and the session its first picture opened.
pub(crate) struct Decoder<'v, F: FrontEnd> {
    vaapi: &'v Vaapi,
    device: Option<usize>,
    limits: Limits,
    stream: F,
    steps: Vec<Step<F::Job>>,
    session: Option<Opened>,
    setup: Duration,
    /// Whether a failure left the session in a state not worth going on from.
    broken: bool,
    /// Asked before each picture is read out; where it says no, the picture isn't.
    wanted: Option<Box<dyn FnMut() -> bool>>,
}

/// A session and what the decoder keeps beside it.
struct Opened {
    session: Session,
    name: String,
    format: Format,
    /// The format of the picture last decoded into each slot, for its crop.
    slot_formats: Vec<Format>,
    /// The range mapping of the picture last decoded into each slot.
    slot_maps: Vec<Option<[Option<u8>; 2]>>,
    /// Whether each slot holds a frame filled from another.
    filled: Vec<bool>,
    /// Whether each slot holds a picture handed to the driver, which it may put out.
    holds: Vec<bool>,
    /// Whether each slot holds a picture put out unread and not waited for: it is waited for
    /// before the slot is decoded or copied into again.
    unwaited: Vec<bool>,
    /// Pictures dropped before the driver saw them.
    dropped: u64,
    /// The picture being handed on.
    frame: Vec<u8>,
}

impl<'v, F: FrontEnd> Decoder<'v, F> {
    /// A decoder that will open its session on the render node numbered `device`, or on the
    /// first that decodes the stream.
    pub(crate) fn new(vaapi: &'v Vaapi, device: Option<usize>, limits: &Limits) -> Self {
        Self {
            vaapi,
            device,
            limits: *limits,
            stream: F::new(limits),
            steps: Vec::new(),
            session: None,
            setup: Duration::ZERO,
            broken: false,
            wanted: None,
        }
    }

    /// Has each picture read out only where `wanted`, asked just before, says so. A picture it
    /// passes over reaches the sink with its size and order and no samples, and is waited for
    /// only before its slot is used again. None reads every picture.
    pub(crate) fn set_wanted(&mut self, wanted: Option<Box<dyn FnMut() -> bool>>) {
        self.wanted = wanted;
    }

    /// The node and its driver's description of itself, once a session is open.
    pub(crate) fn name(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.name.as_str())
    }

    /// The format the session was opened for, once it is.
    pub(crate) fn format(&self) -> Option<Format> {
        self.session.as_ref().map(|s| s.format)
    }

    /// What the stream held besides its pictures.
    pub(crate) fn stats(&self) -> Stats {
        let mut stats = self.stream.stats();
        if let Some(s) = &self.session {
            stats.dropped_pictures += s.dropped;
        }
        stats
    }

    /// How long opening the session took.
    pub(crate) fn setup_time(&self) -> Duration {
        self.setup
    }

    /// Tags the units that follow: the pictures they bring report it ([`Frame::tag`]).
    pub(crate) fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }

    /// Takes the stream's next unit and does what it allows, handing decoded pictures to `sink`.
    pub(crate) fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.guarded(|d| {
            d.stream.push(unit, &mut d.steps)?;
            d.run(sink)
        })
    }

    /// Ends the stream: decodes what's left and hands on every picture still waiting.
    pub(crate) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.guarded(|d| {
            d.stream.finish(&mut d.steps)?;
            d.run(sink)
        })
    }

    /// Runs `f`, refusing to after a failure.
    fn guarded(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(), DecodeError>,
    ) -> Result<(), DecodeError> {
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the decoder failed earlier".to_owned(),
            ));
        }
        let result = f(self);
        self.broken = result.is_err();
        result
    }

    /// Takes the steps the stream gave.
    fn run(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        for step in std::mem::take(&mut self.steps) {
            match step {
                Step::Decode(job) => {
                    let stale = self
                        .session
                        .as_ref()
                        .is_some_and(|s| !s.fits(&*job) && job.restarts());
                    if stale && let Some(mut old) = self.session.take() {
                        // The pictures put out unread are waited for before their surfaces go.
                        old.settle_all()?;
                    }
                    if self.session.is_none() {
                        let started = Instant::now();
                        self.session = Some(self.open(job.format())?);
                        self.setup += started.elapsed();
                    }
                    if let Some(s) = self.session.as_mut() {
                        s.decode(&*job)?;
                    }
                }
                Step::Conceal { from, to } => {
                    if let Some(s) = self.session.as_mut() {
                        s.conceal(from, to)?;
                    }
                }
                Step::Output { slot, order, tag } => {
                    if let Some(s) = self.session.as_mut() {
                        let read = self.wanted.as_mut().is_none_or(|w| w());
                        s.output(slot, (order, tag), read, sink)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn open(&self, format: &Format) -> Result<Opened, DecodeError> {
        let profiles = F::Job::profiles(format)?;
        let (session, name) = open(self.vaapi, self.device, format, profiles, &self.limits)?;
        Ok(Opened {
            session,
            name,
            format: *format,
            slot_formats: vec![*format; usize::from(format.slots)],
            slot_maps: vec![None; usize::from(format.slots)],
            filled: vec![false; usize::from(format.slots)],
            holds: vec![false; usize::from(format.slots)],
            unwaited: vec![false; usize::from(format.slots)],
            dropped: 0,
            frame: Vec::new(),
        })
    }
}

impl Opened {
    /// Whether the session decodes `job`'s format ([`fits`]).
    fn fits<J: Picture>(&self, job: &J) -> bool {
        fits(&self.format, job.format(), J::fixed_profile())
    }

    /// Waits for every picture put out unread, before the session is closed.
    fn settle_all(&mut self) -> Result<(), DecodeError> {
        for slot in 0..self.unwaited.len() {
            self.settle(slot)?;
        }
        Ok(())
    }

    /// Decodes a picture, after checking its sequence fits the session.
    fn decode<J: Picture>(&mut self, job: &J) -> Result<(), DecodeError> {
        let f = job.format();
        if !self.fits(job) {
            return Err(DecodeError::Unsupported(
                "a later sequence larger than the session, or in another format".to_owned(),
            ));
        }
        let slot = usize::from(job.slot());
        self.settle(slot)?;
        if let Some(entry) = self.slot_formats.get_mut(slot) {
            *entry = *f;
        }
        if let Some(entry) = self.slot_maps.get_mut(slot) {
            *entry = job.range_map();
        }
        if let Some(entry) = self.filled.get_mut(slot) {
            *entry = false;
        }
        let submitted = job.submit(&mut self.session, &self.filled)?;
        if submitted == Submitted::Dropped {
            self.dropped += 1;
        }
        if let Some(entry) = self.holds.get_mut(slot) {
            *entry = submitted == Submitted::Decoded;
        }
        Ok(())
    }

    /// Waits for the picture in `slot` if it went out unread and wasn't waited for: the
    /// driver fails a later wait on a surface decoded into again before the last decode into
    /// it was waited for.
    fn settle(&mut self, slot: usize) -> Result<(), DecodeError> {
        if let Some(entry) = self.unwaited.get_mut(slot)
            && std::mem::replace(entry, false)
        {
            self.session.wait(slot)?;
        }
        Ok(())
    }

    /// Fills slot `to`, a frame inferred for a gap, from slot `from`.
    fn conceal(&mut self, from: u8, to: u8) -> Result<(), DecodeError> {
        self.settle(usize::from(from))?;
        self.settle(usize::from(to))?;
        self.session.copy(usize::from(from), usize::from(to))?;
        if let Some(entry) = self.filled.get_mut(usize::from(to)) {
            *entry = true;
        }
        let holds = self.holds.get(usize::from(from)).copied().unwrap_or(false);
        if let Some(entry) = self.holds.get_mut(usize::from(to)) {
            *entry = holds;
        }
        let format = self.slot_formats.get(usize::from(from)).copied();
        if let (Some(format), Some(entry)) = (format, self.slot_formats.get_mut(usize::from(to))) {
            *entry = format;
        }
        Ok(())
    }

    /// Reads out the picture in `slot` and hands it on, unless the slot holds nothing decoded;
    /// without `read`, hands it on with no samples.
    fn output(
        &mut self,
        slot: u8,
        (order, tag): (i32, Option<u64>),
        read: bool,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        if self.holds.get(usize::from(slot)) != Some(&true) {
            return Ok(());
        }
        let format = self
            .slot_formats
            .get(usize::from(slot))
            .copied()
            .ok_or(DecodeError::Internal("a slot past the surfaces"))?;
        let [x, y, width, height] = format.crop;
        let crop = Crop {
            origin: [x, y],
            size: [width, height],
            bytes: if format.bit_depth > 8 { 2 } else { 1 },
        };
        if !read {
            if let Some(entry) = self.unwaited.get_mut(usize::from(slot)) {
                *entry = true;
            }
            let frame = Frame {
                size: [width, height],
                data: &[],
                order,
                tag,
            };
            return sink(&frame).map_err(|e| DecodeError::Write(e.kind()));
        }
        self.session
            .read(usize::from(slot), &crop, &mut self.frame)?;
        if let Some(Some(map)) = self.slot_maps.get(usize::from(slot)) {
            pieria_gpu::decode::vc1::range_map(&mut self.frame, [width, height], *map);
        }
        let frame = Frame {
            size: [width, height],
            data: &self.frame,
            order,
            tag,
        };
        sink(&frame).map_err(|e| DecodeError::Write(e.kind()))
    }
}
