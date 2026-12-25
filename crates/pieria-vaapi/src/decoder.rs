//! Decoding through VA-API: [`Decoder`] runs a stream front end's steps on a render node,
//! opening a session on the first node whose driver decodes the stream's format once its first
//! picture comes, and handing on each decoded picture as NV12 or P010 in output order.

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::{Format, Frame, Stats, Step};

use crate::Vaapi;
use crate::error::{DecodeError, unsupported};
use crate::lent::Picture as Lent;
use crate::open::open;
use crate::process::{Process, Processor};
use crate::readback::Crop;
use crate::slots::spares;
use crate::sys::Session;

/// How many surfaces a decoder has beyond its slots' where its pictures are processed: each keeps
/// the surface it was made from until it is waited for. Without a spare one the decoder waits for
/// that picture's job, never for the encoder. More were no faster
/// (`docs/benchmarks/2026-12-25-transcode-surfaces.md`).
const SOURCES: usize = 2;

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
    /// Where its chroma samples sit, as its sequence says, and whether its samples use the full
    /// range; none where the codec's sequences don't say both.
    fn colour(&self) -> Option<(u8, bool)> {
        None
    }
    /// Whether it adds to the picture its slot holds already: the second field of an MPEG-2 frame
    /// coded as two, decoded into the surface its first is in.
    fn continues(&self) -> bool {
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
    /// Who pictures are lent to, and how many it may hold at once.
    lending: Option<Lending>,
    /// What pictures are processed with, where they are.
    processor: Option<Processor>,
}

/// Who pictures are lent to.
struct Lending {
    spare: usize,
    to: Box<dyn FnMut(Lent)>,
}

/// Where a picture put out goes.
struct To<'a> {
    /// Whether it is looked at: otherwise it's handed on with no samples.
    read: bool,
    lending: Option<&'a mut Lending>,
    processor: Option<&'a mut Processor>,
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
    /// Where the chroma samples sit of the picture last decoded into each slot, and its range,
    /// where its sequence says.
    slot_colours: Vec<Option<(u8, bool)>>,
    /// Whether each slot holds a frame filled from another.
    filled: Vec<bool>,
    /// Whether each slot holds a picture handed to the driver, which it may put out.
    holds: Vec<bool>,
    /// Pictures dropped before the driver saw them.
    dropped: u64,
    /// The picture being handed on.
    frame: Vec<u8>,
    limits: Limits,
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
            lending: None,
            processor: None,
        }
    }

    /// Has the pictures to come processed as `process` says.
    pub(crate) fn set_process(&mut self, process: Process) {
        match self.processor.as_mut() {
            Some(p) => p.set(process),
            None => self.processor = Some(Processor::new(process)),
        }
    }

    /// Has each picture read out only where `wanted`, asked just before, says so. A picture it
    /// passes over reaches the sink with its size and order and no samples, and is waited for
    /// only before its slot is used again. None reads every picture.
    pub(crate) fn set_wanted(&mut self, wanted: Option<Box<dyn FnMut() -> bool>>) {
        self.wanted = wanted;
    }

    /// Has pictures lent to `to`, which holds at most `spare` at once.
    pub(crate) fn set_lending(&mut self, spare: usize, to: Box<dyn FnMut(Lent)>) {
        self.lending = Some(Lending { spare, to });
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
                    if stale && let Some(old) = self.session.take() {
                        // The pictures put out unread are waited for before their surfaces go.
                        old.session.settle_all()?;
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
                        let to = To {
                            read,
                            lending: self.lending.as_mut(),
                            processor: self.processor.as_mut(),
                        };
                        s.output(slot, (order, tag), to, sink)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn open(&self, format: &Format) -> Result<Opened, DecodeError> {
        let profiles = F::Job::profiles(format)?;
        let spare = match (&self.processor, &self.lending) {
            (Some(_), _) => SOURCES,
            (None, Some(lending)) => lending.spare,
            (None, None) => 0,
        };
        let sample_bytes = if format.bit_depth > 8 { 2 } else { 1 };
        let spare = spares(&self.limits, (format.coded_extent, sample_bytes), spare);
        let open = |spare| {
            let wanted = (format, profiles, spare);
            open(self.vaapi, self.device, wanted, &self.limits)
        };
        // Where the driver gives no spare surfaces, no picture is lent.
        let (session, name) = match open(spare) {
            Err(_) if spare > 0 => open(0)?,
            opened => opened?,
        };
        Ok(Opened {
            session,
            name,
            format: *format,
            slot_formats: vec![*format; usize::from(format.slots)],
            slot_maps: vec![None; usize::from(format.slots)],
            slot_colours: vec![None; usize::from(format.slots)],
            filled: vec![false; usize::from(format.slots)],
            holds: vec![false; usize::from(format.slots)],
            dropped: 0,
            frame: Vec::new(),
            limits: self.limits,
        })
    }
}

impl Opened {
    /// Whether the session decodes `job`'s format ([`fits`]).
    fn fits<J: Picture>(&self, job: &J) -> bool {
        fits(&self.format, job.format(), J::fixed_profile())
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
        if !job.continues() {
            self.session.renew(slot)?;
        }
        if let Some(entry) = self.slot_formats.get_mut(slot) {
            *entry = *f;
        }
        if let Some(entry) = self.slot_colours.get_mut(slot) {
            *entry = job.colour();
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

    /// Fills slot `to`, a frame inferred for a gap, from slot `from`.
    fn conceal(&mut self, from: u8, to: u8) -> Result<(), DecodeError> {
        self.session.renew(usize::from(to))?;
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
        let colour = self.slot_colours.get(usize::from(from)).copied();
        if let (Some(colour), Some(entry)) = (colour, self.slot_colours.get_mut(usize::from(to))) {
            *entry = colour;
        }
        Ok(())
    }

    /// Reads out the picture in `slot` and hands it on, unless the slot holds nothing decoded;
    /// without `read`, or once lent, hands it on with no samples.
    fn output(
        &mut self,
        slot: u8,
        (order, tag): (i32, Option<u64>),
        to: To<'_>,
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
        if to.read && to.processor.is_some() {
            return self.processed((slot, crop), (order, tag), to, sink);
        }
        let read = to.read;
        let lent = read && to.lending.is_some_and(|to| self.lend(slot, crop, to));
        if !read || lent {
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

    /// Processes the picture in `slot` and hands it on, lent where there is a taker and another
    /// surface to go on with.
    fn processed(
        &mut self,
        (slot, crop): (u8, Crop),
        (order, tag): (i32, Option<u64>),
        to: To<'_>,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        let processor = to
            .processor
            .ok_or(DecodeError::Internal("processing with no processor"))?;
        if !matches!(self.slot_maps.get(usize::from(slot)), Some(None)) {
            return Err(unsupported("processing a range-mapped picture"));
        }
        let held = to.lending.as_ref().map_or(0, |l| l.spare);
        let colour = self.slot_colours.get(usize::from(slot));
        let at = (usize::from(slot), &crop, colour.copied().flatten());
        let mut picture = processor.run(&mut self.session, at, (held, &self.limits))?;
        let size = picture.size();
        self.frame.clear();
        match to.lending {
            Some(lending) if processor.spares() => (lending.to)(picture),
            _ => picture.read(&self.limits, &mut self.frame)?,
        }
        let frame = Frame {
            size,
            data: &self.frame,
            order,
            tag,
        };
        sink(&frame).map_err(|e| DecodeError::Write(e.kind()))
    }

    /// Lends the picture in `slot` to `lending`, where its surface holds it as an encoder takes
    /// it, from the top left, and there are surfaces to go on with. Whether it did.
    fn lend(&mut self, slot: u8, crop: Crop, lending: &mut Lending) -> bool {
        let slot = usize::from(slot);
        let Some(written) = self.slot_formats.get(slot).map(|f| f.coded_extent) else {
            return false;
        };
        if crop.origin != [0, 0] || !matches!(self.slot_maps.get(slot), Some(None)) {
            return false;
        }
        let Some(surface) = self.session.lend(slot) else {
            return false;
        };
        (lending.to)(Lent::new(surface, crop, written));
        true
    }
}

#[cfg(test)]
mod tests;
