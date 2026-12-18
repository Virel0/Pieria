//! Decoding AV1, VC-1 and VP9 through NVDEC ([`Vc1Decoder`] for VC-1, [`Vp9Decoder`] for VP9):
//! [`Av1Decoder`] runs `pieria-gpu`'s AV1 front end
//! ([`pieria_gpu::decode::av1::Stream`]), the same as its Vulkan Video decoder, and takes each
//! step on NVIDIA's decoder: a frame decoded into a surface, or a surface copied out as the next
//! frame shown. The decoder is opened when the first frame comes, for that frame's size: NVDEC
//! puts a frame of another size out scaled to its surfaces' size, so such a frame is refused
//! (docs/decisions/nvdec.md).

mod av1;
mod layout;
#[cfg(test)]
mod test_streams;
mod vc1;
mod vp9;

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::av1::{Av1Step, Job, SLOTS, Stream};
use pieria_gpu::decode::{DecodeError, Format, Frame, Stats, Step};

use crate::Error;
use crate::ffi::cuvid;
use crate::sys::{Nvdec, Params, Submission};

pub(crate) use av1::{starts_inside, tiles_inside};
pub use layout::{Av1Layout, DeviceSizes};
pub use vc1::Vc1Decoder;
pub use vp9::Vp9Decoder;

/// Checks a VC-1 picture against NVDEC's surfaces and lays it out as NVDEC takes it, without a
/// GPU, for the fuzz targets.
#[doc(hidden)]
pub fn check_vc1(job: &pieria_gpu::decode::vc1::Job) -> Result<(), Error> {
    vc1::picture(job).map(|_| ())
}

/// Checks a VP9 frame against NVDEC's surfaces and lays it out as NVDEC takes it, without a GPU,
/// for the fuzz targets.
#[doc(hidden)]
pub fn check_vp9(job: &pieria_gpu::decode::vp9::Job) -> Result<(), Error> {
    vp9::picture(job).map(|_| ())
}

/// Whether NVDEC may be used here: NVIDIA's libraries for it load. No CUDA context is made and
/// no device is opened, so a machine with the libraries and no usable NVIDIA GPU says yes too.
pub fn present() -> bool {
    crate::sys::libraries_load()
}

/// Where decoded frames go: called with each in output order.
pub type Sink<'a> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 'a;

/// An open decoder and what it was opened for.
struct Session {
    nvdec: Nvdec,
    layout: Av1Layout,
    /// The `FrameWidth` of the frame last decoded into each surface, before any upscaling.
    widths: [u32; SLOTS as usize],
    /// The surfaces decoded into whose status is still to be read, oldest first.
    unchecked: Vec<u8>,
}

/// Decodes AV1 on an NVIDIA GPU through NVDEC.
pub struct Av1Decoder {
    device: u32,
    limits: Limits,
    stream: Stream,
    steps: Vec<Av1Step>,
    session: Option<Session>,
    setup: Duration,
    broken: bool,
    picture: Vec<u8>,
}

impl Av1Decoder {
    /// A decoder that opens NVDEC on the CUDA device numbered `device` from 0 when the first
    /// frame comes.
    pub fn new(device: u32, limits: &Limits) -> Self {
        Self {
            device,
            limits: *limits,
            stream: Stream::new(limits),
            steps: Vec::new(),
            session: None,
            setup: Duration::ZERO,
            broken: false,
            picture: Vec::new(),
        }
    }

    /// The device's name, once the decoder is open.
    pub fn device_name(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.nvdec.name())
    }

    /// The format the decoder was opened for, once it is: the first frame's, with its size as
    /// the coded size.
    pub fn format(&self) -> Option<Format> {
        self.session.as_ref().map(|s| s.layout.format())
    }

    /// What the stream held besides its frames.
    pub fn stats(&self) -> Stats {
        self.stream.stats()
    }

    /// How long opening NVDEC took: loading the driver, the CUDA context and the decoder.
    pub fn setup_time(&self) -> Duration {
        self.setup
    }

    /// Tags the temporal units that follow: each frame they show reports the tag
    /// ([`Frame::tag`]).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }

    /// Takes the stream's next temporal unit and does what it allows, handing frames shown to
    /// `sink` as they come. A frame the driver reports it failed to decode stops the decoder
    /// with [`DecodeError::Failed`] before any frame copied out after it is handed on.
    pub fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Error> {
        self.guarded(|d| {
            d.stream.push(unit, &mut d.steps)?;
            d.run(sink)
        })
    }

    /// Ends the stream, waiting for every frame decoded and checking its status.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Error> {
        self.guarded(|d| {
            d.run(sink)?;
            match d.session.as_mut() {
                Some(s) => s.check(true),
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
                Step::Decode(job) => self.decode(&job)?,
                Step::Output { slot, order, tag } => {
                    let Some(s) = self.session.as_mut() else {
                        continue;
                    };
                    s.read(slot, &mut self.picture)?;
                    let frame = Frame {
                        size: s.layout.size(),
                        data: &self.picture,
                        order,
                        tag,
                    };
                    sink(&frame).map_err(|e| DecodeError::Write(e.kind()))?;
                }
                Step::Conceal { .. } => {
                    return Err(DecodeError::Internal("a concealment step in AV1").into());
                }
            }
        }
        Ok(())
    }

    /// Decodes `job`, opening the decoder for it if it is the first.
    fn decode(&mut self, job: &Job) -> Result<(), Error> {
        let session = match self.session.as_mut() {
            Some(session) => session,
            None => {
                let started = Instant::now();
                let session = Session::open(self.device, job, &self.limits)?;
                self.setup = started.elapsed();
                self.session.insert(session)
            }
        };
        session.decode(job)
    }
}

impl Session {
    /// Opens NVDEC on `device` for the stream of `job`, its first frame, refusing a format or
    /// size NVDEC doesn't decode there before creating the decoder.
    fn open(device: u32, job: &Job, limits: &Limits) -> Result<Self, Error> {
        let mut nvdec = Nvdec::open(device)?;
        let depth = job.format.bit_depth;
        let caps = nvdec
            .caps(cuvid::CODEC_AV1, depth)?
            .filter(|c| c.output)
            .ok_or_else(|| unsupported(format!("NVDEC here doesn't decode {depth}-bit AV1")))?;
        let device = DeviceSizes {
            smallest: caps.min,
            largest: caps.max,
            macroblocks: caps.max_macroblocks,
        };
        let layout = Av1Layout::new(job, device, limits)?;
        nvdec.create(cuvid::CODEC_AV1, depth, layout.surface(), SLOTS)?;
        Ok(Self {
            nvdec,
            layout,
            widths: [0; SLOTS as usize],
            unchecked: Vec::new(),
        })
    }

    fn decode(&mut self, job: &Job) -> Result<(), Error> {
        let p = self.layout.picture(job, &self.widths)?;
        // A surface about to be decoded into again has the status of its last decode read
        // first.
        if self.unchecked.contains(&job.slot) {
            self.check(true)?;
        }
        self.nvdec.decode(&Submission {
            slot: job.slot,
            macroblocks: p.macroblocks,
            reference: p.reference,
            intra: p.intra,
            bitstream: &job.bitstream,
            slices: p.slices,
            offsets: &p.offsets,
            codec: Params::Av1(Box::new(p.av1)),
        })?;
        if let Some(width) = self.widths.get_mut(usize::from(job.slot)) {
            *width = job.header.size.frame_width;
        }
        self.unchecked.push(job.slot);
        Ok(())
    }

    /// Copies the frame in `slot` into `out`, then reads the status of the decodes done by
    /// then, the frame's among them.
    fn read(&mut self, slot: u8, out: &mut Vec<u8>) -> Result<(), Error> {
        self.nvdec.read(slot, self.layout.size(), out)?;
        self.check(false)
    }

    /// Reads the status of the decodes not yet checked, as [`check_statuses`] does.
    fn check(&mut self, all: bool) -> Result<(), Error> {
        check_statuses(
            &mut self.nvdec,
            &mut self.unchecked,
            self.layout.size(),
            all,
        )
    }
}

/// Reads the status of the decodes into the surfaces `unchecked` lists, failing at the first
/// that failed; those still in progress are kept there for later, unless `all`, which waits
/// for them by copying them out at `size`.
pub(crate) fn check_statuses(
    nvdec: &mut Nvdec,
    unchecked: &mut Vec<u8>,
    size: [u32; 2],
    all: bool,
) -> Result<(), Error> {
    let mut left = Vec::new();
    for slot in std::mem::take(unchecked) {
        let mut status = nvdec.status(slot)?;
        if all && status == Some(cuvid::STATUS_IN_PROGRESS) {
            // Copying a surface out waits for its decode.
            nvdec.read(slot, size, &mut Vec::new())?;
            status = nvdec.status(slot)?;
        }
        match status {
            // None where the driver reports no status for the codec.
            None | Some(cuvid::STATUS_SUCCESS) => {}
            Some(cuvid::STATUS_IN_PROGRESS) => left.push(slot),
            Some(code) => {
                return Err(DecodeError::Failed(i32::try_from(code).unwrap_or(-1)).into());
            }
        }
    }
    *unchecked = left;
    Ok(())
}

fn unsupported(why: String) -> Error {
    Error::Decode(DecodeError::Unsupported(why))
}
