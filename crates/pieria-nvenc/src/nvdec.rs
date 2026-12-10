//! Decoding AV1 through NVDEC: [`Av1Decoder`] runs `pieria-gpu`'s AV1 front end
//! ([`pieria_gpu::decode::av1::Stream`]), the same as its Vulkan Video decoder, and takes each
//! step on NVIDIA's decoder: a frame decoded into a surface, or a surface copied out as the next
//! frame shown. The decoder is opened when the first frame comes, for that frame's size: NVDEC
//! puts a frame of another size out scaled to its surfaces' size, so such a frame is refused
//! (docs/decisions/nvdec.md).

mod av1;

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::av1::{Av1Step, Job, SLOTS, Stream};
use pieria_gpu::decode::{DecodeError, Format, Frame, Stats, Step};

use crate::Error;
use crate::ffi::cuvid;
use crate::sys::{Nvdec, Submission};

/// Where decoded frames go: called with each in output order.
pub type Sink<'a> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 'a;

/// Checks `job` against a decoder of surfaces of `surface` (even) that decodes frames from
/// `smallest` up, and lays it out as NVDEC takes it, without a GPU: what the decoder does before
/// each frame reaches the driver, for tests and fuzzing.
pub fn check_av1(job: &Job, surface: [u32; 2], smallest: [u32; 2]) -> Result<(), Error> {
    av1::picture(job, surface, smallest, &[0; SLOTS as usize]).map(|_| ())
}

/// An open decoder and what it was opened for.
struct Session {
    nvdec: Nvdec,
    format: Format,
    /// The device's smallest frame.
    smallest: [u32; 2],
    /// The size of every frame: the first's.
    size: [u32; 2],
    /// The surfaces' size: `size`, each rounded up to even.
    surface: [u32; 2],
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
        self.session.as_ref().map(|s| s.format)
    }

    /// What the stream held besides its frames.
    pub fn stats(&self) -> Stats {
        self.stream.stats()
    }

    /// How long opening NVDEC took: loading the driver, the CUDA context and the decoder.
    pub fn setup_time(&self) -> Duration {
        self.setup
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
                Step::Output { slot, order } => {
                    let Some(s) = self.session.as_mut() else {
                        continue;
                    };
                    s.read(slot, &mut self.picture)?;
                    let frame = Frame {
                        size: s.size,
                        data: &self.picture,
                        order,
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
    /// size NVDEC doesn't decode there.
    fn open(device: u32, job: &Job, limits: &Limits) -> Result<Self, Error> {
        let mut nvdec = Nvdec::open(device)?;
        let format = job.format;
        let depth = format.bit_depth;
        let caps = nvdec
            .caps(cuvid::CODEC_AV1, depth)?
            .filter(|c| c.output)
            .ok_or_else(|| unsupported(format!("NVDEC here doesn't decode {depth}-bit AV1")))?;
        let size = job.setup.size;
        let surface = size.map(|s| s.next_multiple_of(2));
        let [w, h] = surface;
        let macroblocks = u64::from(w.div_ceil(16)) * u64::from(h.div_ceil(16));
        let bytes = u64::from(w) * u64::from(h) * 3 / 2 * u64::from(depth.div_ceil(8));
        limits.allocation(bytes, 0)?;
        if w > caps.max[0] || h > caps.max[1] || macroblocks > u64::from(caps.max_macroblocks) {
            let [mw, mh] = caps.max;
            return Err(unsupported(format!(
                "a {}x{} frame is larger than NVDEC here decodes, {mw}x{mh}",
                size[0], size[1]
            )));
        }
        nvdec.create(cuvid::CODEC_AV1, depth, surface, SLOTS)?;
        Ok(Self {
            nvdec,
            format: Format {
                coded_extent: size,
                ..format
            },
            smallest: caps.min,
            size,
            surface,
            widths: [0; SLOTS as usize],
            unchecked: Vec::new(),
        })
    }

    fn decode(&mut self, job: &Job) -> Result<(), Error> {
        let [w, h] = job.setup.size;
        let [min_w, min_h] = self.smallest;
        if w < min_w || h < min_h {
            return Err(unsupported(format!(
                "a {w}x{h} frame is below NVDEC's smallest here, {min_w}x{min_h}"
            )));
        }
        if job.setup.size != self.size {
            let [fw, fh] = self.size;
            return Err(unsupported(format!(
                "a {w}x{h} frame after {fw}x{fh} ones (NVDEC puts frames of another size out \
                 scaled)"
            )));
        }
        // A surface about to be decoded into again has the status of its last decode read
        // first.
        if self.unchecked.contains(&job.slot) {
            self.check(true)?;
        }
        let p = av1::picture(job, self.surface, self.smallest, &self.widths)?;
        self.nvdec.decode(&Submission {
            slot: job.slot,
            macroblocks: p.macroblocks,
            reference: p.reference,
            intra: p.intra,
            bitstream: &job.bitstream,
            slices: p.slices,
            offsets: &p.offsets,
            av1: p.av1,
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
        self.nvdec.read(slot, self.size, out)?;
        self.check(false)
    }

    /// Reads the status of the decodes not yet checked, failing at the first that failed; those
    /// still in progress are left for later, unless `all`, which waits for them.
    fn check(&mut self, all: bool) -> Result<(), Error> {
        let mut left = Vec::new();
        for slot in std::mem::take(&mut self.unchecked) {
            let mut status = self.nvdec.status(slot)?;
            if all && status == Some(cuvid::STATUS_IN_PROGRESS) {
                // Copying a surface out waits for its decode.
                self.nvdec.read(slot, self.size, &mut Vec::new())?;
                status = self.nvdec.status(slot)?;
            }
            match status {
                // None where the driver reports no status for AV1.
                None | Some(cuvid::STATUS_SUCCESS) => {}
                Some(cuvid::STATUS_IN_PROGRESS) => left.push(slot),
                Some(code) => {
                    return Err(DecodeError::Failed(i32::try_from(code).unwrap_or(-1)).into());
                }
            }
        }
        self.unchecked = left;
        Ok(())
    }
}

fn unsupported(why: String) -> Error {
    Error::Decode(DecodeError::Unsupported(why))
}
