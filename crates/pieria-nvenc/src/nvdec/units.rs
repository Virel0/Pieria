//! Decoding H.264, H.265 and MPEG-2 through NVDEC: [`UnitDecoder`] runs `pieria-gpu`'s front end for
//! the first two, the same as Vulkan Video's and VA-API's decoders, and `pieria-mpeg2`'s for the last,
//! and takes each step on NVIDIA's decoder, which reads the slice headers itself. It is opened when the first picture comes, for
//! that picture's sequence; a sequence of another size, bit depth or window is refused, as NVDEC
//! puts pictures out at its surfaces' size (docs/decisions/nvdec.md).

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::{Format, Stats, Step};

use super::handing::{Due, Handing};
use super::{Lending, Sink, check_statuses, unsupported};
use crate::Error;
use crate::sys::{Field, Nvdec, Params, Submission};

/// The most slots a decoded picture buffer has: 16 pictures and the one being decoded.
pub(crate) const MOST_SLOTS: usize = 17;

/// A stream's front end.
pub trait Front {
    /// Its pictures to decode.
    type Job: Unit;
    /// A front end at a stream's start.
    fn new(limits: &Limits) -> Self;
    /// Takes the next NAL unit, or MPEG-2's next bytes, adding the steps it allows.
    fn push(&mut self, unit: &[u8], steps: &mut Vec<Step<Self::Job>>) -> Result<(), Error>;
    /// Ends the stream, adding the steps left.
    fn finish(&mut self, steps: &mut Vec<Step<Self::Job>>) -> Result<(), Error>;
    /// What the stream held besides its pictures.
    fn stats(&self) -> Stats;
    /// Tags the units that follow.
    fn set_tag(&mut self, tag: Option<u64>);
}

/// A picture to decode.
pub trait Unit {
    /// Its codec: the header's number for it, and its name.
    const CODEC: (u32, &'static str);
    /// Its sequence's sizes.
    fn format(&self) -> &Format;
    /// The slot it decodes into.
    fn slot(&self) -> u8;
    /// Its data, and where each slice's start code is in it.
    fn data(&self) -> (&[u8], &[u32]);
    /// What NVDEC takes for it.
    fn picture(&self, places: &Places) -> Result<Picture, Error>;
    /// What NVDEC takes for a picture of this sequence that repeats the one in slot `from`, and that
    /// picture's data: one slice after its start code. Only where [`Step::Conceal`] comes.
    fn repeating(&self, from: u8, places: &Places) -> Result<(Picture, Vec<u8>), Error>;
}

/// One picture for NVDEC, besides its data.
pub struct Picture {
    pub(crate) codec: Params,
    /// Which field of its frame it is, or none for a whole one.
    pub(crate) field: Option<Field>,
    pub(crate) reference: bool,
    pub(crate) intra: bool,
}

/// Which slots hold a picture, each on the surface of its own number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Places([bool; MOST_SLOTS]);

impl Places {
    pub(crate) fn new() -> Self {
        Self([false; MOST_SLOTS])
    }

    /// The surface that holds the picture of `slot`, or none where nothing does.
    pub(crate) fn of(&self, slot: u8) -> Option<u8> {
        let held = self.0.get(usize::from(slot)).copied().unwrap_or(false);
        held.then_some(slot)
    }

    /// The surface to decode a new picture of `slot` into, of a decoder's `surfaces`, or none where
    /// it has no such one.
    pub(crate) fn decoded(&mut self, slot: u8, surfaces: u8) -> Option<u8> {
        let held = self.0.get_mut(usize::from(slot))?;
        *held = slot < surfaces;
        held.then_some(slot)
    }
}

/// An open decoder and what it was opened for.
struct Session {
    nvdec: Nvdec,
    format: Format,
    places: Places,
    /// The surfaces decoded into whose status is still to be read, oldest first.
    unchecked: Vec<u8>,
}

/// Decodes H.264, H.265 or MPEG-2 on an NVIDIA GPU through NVDEC.
pub struct UnitDecoder<F: Front> {
    limits: Limits,
    stream: F,
    steps: Vec<Step<F::Job>>,
    /// The frames inferred before the next picture to decode: the slot of the picture that stands in
    /// for each, and its own.
    inferred: Vec<[u8; 2]>,
    session: Option<Session>,
    setup: Duration,
    broken: bool,
    handing: Handing,
}

impl<F: Front> UnitDecoder<F> {
    /// A decoder that opens NVDEC on the CUDA device numbered `device` from 0 when the first
    /// picture comes.
    pub fn new(device: u32, limits: &Limits) -> Self {
        Self {
            limits: *limits,
            stream: F::new(limits),
            steps: Vec::new(),
            inferred: Vec::new(),
            session: None,
            setup: Duration::ZERO,
            broken: false,
            handing: Handing::new(device),
        }
    }

    /// Keeps pictures on the GPU as `lending` says; to be called before the first is decoded.
    pub fn set_lending(&mut self, lending: Lending) {
        self.handing.lend(lending);
    }

    /// The device's name, once the decoder is open.
    pub fn device_name(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.nvdec.name())
    }

    /// The format the decoder was opened for, once it is.
    pub fn format(&self) -> Option<Format> {
        self.session.as_ref().map(|s| s.format)
    }

    /// What the stream held besides its pictures.
    pub fn stats(&self) -> Stats {
        self.stream.stats()
    }

    /// How long opening NVDEC took: loading the driver, the CUDA context and the decoder.
    pub fn setup_time(&self) -> Duration {
        self.setup
    }

    /// Tags the units that follow: each picture they start reports the tag
    /// ([`pieria_gpu::decode::Frame::tag`]).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }

    /// Takes the stream's next NAL unit, without a start code, or for MPEG-2 its next bytes, a piece
    /// of any size, and does what it allows, handing pictures to `sink` in output order. A picture the driver reports it failed to decode stops the
    /// decoder with [`pieria_gpu::decode::DecodeError::Failed`].
    pub fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Error> {
        self.guarded(|d| {
            d.stream.push(unit, &mut d.steps)?;
            d.run(sink)
        })
    }

    /// Ends the stream, waiting for every picture decoded and checking its status.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Error> {
        self.guarded(|d| {
            d.stream.finish(&mut d.steps)?;
            d.run(sink)?;
            match d.session.as_mut() {
                Some(s) => check_statuses(&mut s.nvdec, &mut s.unchecked, true),
                None => Ok(()),
            }
        })
    }

    /// Runs `f`, refusing to after a failure.
    fn guarded(&mut self, f: impl FnOnce(&mut Self) -> Result<(), Error>) -> Result<(), Error> {
        if self.broken {
            return Err(unsupported("the decoder failed earlier".to_owned()));
        }
        let result = f(self);
        self.broken = result.is_err();
        result
    }

    fn run(&mut self, sink: &mut Sink<'_>) -> Result<(), Error> {
        for step in std::mem::take(&mut self.steps) {
            match step {
                Step::Decode(job) => self.decode(&*job)?,
                Step::Output { slot, order, tag } => {
                    let Some(s) = self.session.as_mut() else {
                        continue;
                    };
                    let surface = s
                        .places
                        .of(slot)
                        .ok_or(Error::Driver("a picture to put out that no surface holds"))?;
                    let [x, y, w, h] = s.format.crop;
                    let due = Due {
                        slot: surface,
                        origin: [x, y],
                        size: [w, h],
                        order,
                        tag,
                    };
                    let decoded = (&mut s.nvdec, &mut s.unchecked);
                    self.handing.hand_on(decoded, &due, None, sink)?;
                }
                Step::Conceal { from, to } => self.inferred.push([from, to]),
            }
        }
        Ok(())
    }

    /// Decodes `job`, opening the decoder for it if it is the first.
    fn decode(&mut self, job: &F::Job) -> Result<(), Error> {
        let session = match self.session.as_mut() {
            Some(session) => session,
            None => {
                let started = Instant::now();
                let session = Session::open::<F::Job>(&self.handing, job.format(), &self.limits)?;
                self.setup = started.elapsed();
                self.session.insert(session)
            }
        };
        session.decode(job, &std::mem::take(&mut self.inferred))
    }
}

/// Whether a decoder made for `open` decodes pictures of `next`: of the same coded size, bit depth
/// and window, with no more slots.
pub(crate) fn fits(open: &Format, next: &Format) -> bool {
    next.coded_extent == open.coded_extent
        && next.crop == open.crop
        && next.bit_depth == open.bit_depth
        && next.slots <= open.slots
}

impl Session {
    /// Opens NVDEC on `handing`'s device for a stream of `format`, refusing a size NVDEC doesn't
    /// decode there before creating the decoder.
    fn open<J: Unit>(handing: &Handing, format: &Format, limits: &Limits) -> Result<Self, Error> {
        let (codec, name) = J::CODEC;
        let mut nvdec = Nvdec::open(handing.device)?;
        let depth = format.bit_depth;
        let caps = nvdec
            .caps(codec, depth)?
            .filter(|c| c.output)
            .ok_or_else(|| unsupported(format!("NVDEC here doesn't decode {depth}-bit {name}")))?;
        let [w, h] = format.coded_extent;
        limits.allocation(u64::from(w) * u64::from(h) * 3, 0)?;
        let macroblocks = u64::from(w.div_ceil(16)) * u64::from(h.div_ceil(16));
        let ([min_w, min_h], [max_w, max_h]) = (caps.min, caps.max);
        if w > max_w || h > max_h || macroblocks > u64::from(caps.max_macroblocks) {
            return Err(unsupported(format!(
                "a {w}x{h} picture is larger than NVDEC here decodes, {max_w}x{max_h}"
            )));
        }
        if w < min_w || h < min_h {
            return Err(unsupported(format!(
                "a {w}x{h} picture is below NVDEC's smallest here, {min_w}x{min_h}"
            )));
        }
        let [x, y, width, height] = format.crop;
        let target = handing.target((([x, y], [width, height]), depth), limits)?;
        nvdec.create(codec, depth, ([w, h], format.slots), target)?;
        Ok(Self {
            nvdec,
            format: *format,
            places: Places::new(),
            unchecked: Vec::new(),
        })
    }

    /// Decodes `job`, first giving each of the frames `inferred` the picture that stands in for it.
    fn decode<J: Unit>(&mut self, job: &J, inferred: &[[u8; 2]]) -> Result<(), Error> {
        if !fits(&self.format, job.format()) {
            return Err(unsupported(
                "a later sequence of another size, bit depth or window, or of more pictures (NVDEC \
                 decodes one format a decoder)"
                    .to_owned(),
            ));
        }
        for &[from, to] in inferred {
            let (picture, data) = job.repeating(from, &self.places)?;
            self.submit(to, picture, (&data, &[0]))?;
        }
        self.submit(job.slot(), job.picture(&self.places)?, job.data())
    }

    /// Hands NVDEC the `picture` of `slot`: its `bitstream`, and where each slice is in it.
    fn submit(
        &mut self,
        slot: u8,
        picture: Picture,
        (bitstream, offsets): (&[u8], &[u32]),
    ) -> Result<(), Error> {
        let slot = self
            .places
            .decoded(slot, self.format.slots)
            .ok_or(Error::Driver(
                "a picture of a slot the decoder doesn't have",
            ))?;
        // A surface about to be decoded into again has the status of its last decode read
        // first; a frame's two fields have one, read once both are decoded.
        let second = picture.field.is_some_and(|f| f.second);
        if !second && self.unchecked.contains(&slot) {
            check_statuses(&mut self.nvdec, &mut self.unchecked, true)?;
        }
        self.nvdec.decode(&Submission {
            slot,
            macroblocks: self.format.coded_extent.map(|s| s.div_ceil(16)),
            field: picture.field,
            reference: picture.reference,
            intra: picture.intra,
            bitstream,
            slices: u32::try_from(offsets.len()).map_err(|_| Error::Driver("too many slices"))?,
            offsets,
            codec: picture.codec,
        })?;
        if !self.unchecked.contains(&slot) {
            self.unchecked.push(slot);
        }
        Ok(())
    }
}

/// Checks `job` against NVDEC's surfaces, each slot's picture its own, as the driver's call would.
pub(super) fn check<J: Unit>(job: &J) -> Result<(), Error> {
    let mut places = Places::new();
    let slots = job.format().slots;
    for slot in 0..slots {
        places.decoded(slot, slots);
    }
    let (bitstream, offsets) = job.data();
    let slices = u32::try_from(offsets.len()).map_err(|_| Error::Driver("too many slices"))?;
    if !super::starts_inside(offsets, slices, bitstream.len()) {
        return Err(Error::Driver("a slice outside its picture's data"));
    }
    job.picture(&places).map(|_| ())
}

#[cfg(test)]
mod tests;
