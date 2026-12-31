//! Decoding VC-1 through NVDEC: [`Vc1Decoder`] runs `pieria-gpu`'s VC-1 front end
//! ([`pieria_gpu::decode::vc1::Stream`]), the same as VA-API's VC-1 decoder, and takes each step
//! on NVIDIA's decoder. NVDEC reads the picture layer itself: it is given the picture's data
//! with its BDUs' start codes, where each slice starts, the anchors' surfaces, and the
//! sequence's and entry point's flags (`CUVIDVC1PICPARAMS`). The decoder is opened when the
//! first picture comes, for that picture's size; a picture of another size is refused, as
//! NVDEC puts pictures out at its surfaces' size (docs/decisions/nvdec.md).

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::vc1::{Job, SLOTS, Stream, Vc1Step, range_map};
use pieria_gpu::decode::{DecodeError, Format, Stats, Step};
use pieria_headers::vc1::{FrameCoding, PictureType};

use super::handing::{Due, Handing, Mapping};
use super::{Lending, Sink, check_statuses, unsupported};
use crate::Error;
use crate::ffi::cuvid::{self, Vc1PicParams};
use crate::sys::{Nvdec, Params, Submission};

/// An open decoder and what it was opened for.
struct Session {
    nvdec: Nvdec,
    format: Format,
    /// Every picture's size: the first's.
    size: [u32; 2],
    /// The range mapping of the picture last decoded into each surface.
    maps: [Option<[Option<u8>; 2]>; SLOTS as usize],
    /// The surfaces decoded into whose status is still to be read, oldest first.
    unchecked: Vec<u8>,
}

/// Decodes VC-1 on an NVIDIA GPU through NVDEC.
pub struct Vc1Decoder {
    limits: Limits,
    stream: Stream,
    steps: Vec<Vc1Step>,
    session: Option<Session>,
    setup: Duration,
    broken: bool,
    handing: Handing,
}

impl Vc1Decoder {
    /// A decoder that opens NVDEC on the CUDA device numbered `device` from 0 when the first
    /// picture comes.
    pub fn new(device: u32, limits: &Limits) -> Self {
        Self {
            limits: *limits,
            stream: Stream::new(limits),
            steps: Vec::new(),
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

    /// Tags the units that follow: each picture they start reports the tag ([`Frame::tag`]).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }

    /// Has each picture report the tag of the frame at its place in output order instead of
    /// its own frame's ([`Stream::tag_by_place`]).
    pub fn tag_by_place(&mut self) {
        self.stream.tag_by_place();
    }

    /// Takes the stream's next unit (as [`Stream::push`] takes it) and does what it allows,
    /// handing pictures to `sink` in output order. A picture the driver reports it failed to
    /// decode stops the decoder with [`DecodeError::Failed`].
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
                Step::Decode(job) => self.decode(&job)?,
                Step::Output { slot, order, tag } => {
                    let Some(s) = self.session.as_mut() else {
                        continue;
                    };
                    let due = Due {
                        slot,
                        origin: [0, 0],
                        size: s.size,
                        order,
                        tag,
                    };
                    let map = s.maps.get(usize::from(slot)).copied().flatten();
                    let mapping = |picture: &mut Vec<u8>, size| {
                        range_map(picture, size, map.unwrap_or_default());
                    };
                    let mapping = map.map(|_| &mapping as Mapping<'_>);
                    let decoded = (&mut s.nvdec, &mut s.unchecked);
                    self.handing.hand_on(decoded, &due, mapping, sink)?;
                }
                Step::Conceal { .. } => {
                    return Err(DecodeError::Internal("a concealment step in VC-1").into());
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
                let session = Session::open(&self.handing, job, &self.limits)?;
                self.setup = started.elapsed();
                self.session.insert(session)
            }
        };
        session.decode(job)
    }
}

impl Session {
    /// Opens NVDEC on `handing`'s device for the stream of `job`, its first picture, refusing a size
    /// NVDEC doesn't decode there before creating the decoder.
    fn open(handing: &Handing, job: &Job, limits: &Limits) -> Result<Self, Error> {
        let mut nvdec = Nvdec::open(handing.device)?;
        let caps = nvdec
            .caps(cuvid::CODEC_VC1, 8)?
            .filter(|c| c.output)
            .ok_or_else(|| unsupported("NVDEC here doesn't decode VC-1".to_owned()))?;
        let size = picture_size(job);
        let surface = size.map(|s| s.next_multiple_of(2));
        let [w, h] = surface;
        limits.allocation(u64::from(w) * u64::from(h) * 3 / 2, 0)?;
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
        let target = handing.target((([0, 0], size), 8), limits)?;
        nvdec.create(cuvid::CODEC_VC1, 8, (surface, SLOTS), target)?;
        Ok(Self {
            nvdec,
            format: Format {
                coded_extent: surface,
                ..job.format
            },
            size,
            maps: [None; SLOTS as usize],
            unchecked: Vec::new(),
        })
    }

    fn decode(&mut self, job: &Job) -> Result<(), Error> {
        let (size, first) = (picture_size(job), self.size);
        if size != first {
            let ([w, h], [fw, fh]) = (size, first);
            return Err(unsupported(format!(
                "a {w}x{h} picture after {fw}x{fh} ones (NVDEC puts pictures of another size \
                 out scaled)"
            )));
        }
        let p = picture(job)?;
        // A surface about to be decoded into again has the status of its last decode read
        // first.
        if self.unchecked.contains(&job.slot) {
            check_statuses(&mut self.nvdec, &mut self.unchecked, true)?;
        }
        self.nvdec.decode(&Submission {
            slot: job.slot,
            macroblocks: p.macroblocks,
            field: None,
            reference: p.reference,
            intra: p.intra,
            bitstream: &job.bitstream,
            slices: p.slices,
            offsets: &p.offsets,
            codec: Params::Vc1(p.vc1),
        })?;
        if let Some(map) = self.maps.get_mut(usize::from(job.slot)) {
            let entry = [job.entry.range_map_y, job.entry.range_map_uv];
            *map = (entry != [None, None]).then_some(entry);
        }
        self.unchecked.push(job.slot);
        Ok(())
    }
}

/// A picture's size: its coded size.
fn picture_size(job: &Job) -> [u32; 2] {
    [job.coding.size.0, job.coding.size.1]
}

/// One picture for NVDEC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) vc1: Vc1PicParams,
    /// The slices: their count, and where each starts in the job's bitstream (its start code,
    /// in the Advanced profile).
    pub(crate) slices: u32,
    pub(crate) offsets: Vec<u32>,
    /// `PicWidthInMbs` and `FrameHeightInMbs`.
    pub(crate) macroblocks: [u32; 2],
    pub(crate) reference: bool,
    pub(crate) intra: bool,
}

/// Checks `job` against NVDEC's surfaces and gives what NVDEC takes for it, without a GPU.
pub(crate) fn picture(job: &Job) -> Result<Picture, Error> {
    let named = [Some(job.slot), job.forward, job.backward];
    if named.iter().flatten().any(|&s| s >= SLOTS)
        || [job.forward, job.backward].contains(&Some(job.slot))
    {
        return Err(Error::Driver("a VC-1 picture naming a surface it can't"));
    }
    let offsets: Vec<u32> = job.slices.iter().map(|s| s.start).collect();
    let slices = u32::try_from(offsets.len()).map_err(|_| Error::Driver("too many slices"))?;
    if !super::starts_inside(&offsets, slices, job.bitstream.len()) {
        return Err(Error::Driver("a VC-1 slice outside its picture's data"));
    }
    let (c, h) = (&job.coding, &job.header);
    let int = |b: bool| i32::from(b);
    let index = |slot: Option<u8>| slot.map_or(-1, i32::from);
    let intra = matches!(h.kind, PictureType::I | PictureType::Bi);
    let reference = matches!(h.kind, PictureType::I | PictureType::P);
    let size = |s: u32| i32::try_from(s).unwrap_or(i32::MAX);
    let vc1 = Vc1PicParams {
        forward_ref_idx: index(job.forward),
        backward_ref_idx: index(job.backward),
        frame_width: size(c.size.0),
        frame_height: size(c.size.1),
        intra_pic_flag: int(intra),
        ref_pic_flag: int(reference),
        progressive_fcm: int(h.fcm == FrameCoding::Progressive),
        profile: i32::from(c.profile.number()),
        postprocflag: int(c.postproc_flag),
        pulldown: int(c.pulldown),
        interlace: int(c.interlace),
        tfcntrflag: int(c.frame_counter),
        finterpflag: int(c.frame_interpolation),
        psf: int(c.psf),
        multires: int(c.multires),
        syncmarker: int(c.sync_marker),
        rangered: int(c.range_reduction),
        maxbframes: i32::from(c.max_b_frames),
        panscan_flag: int(c.panscan),
        refdist_flag: int(c.refdist),
        extended_mv: int(c.extended_mv),
        dquant: i32::from(c.dquant),
        vstransform: int(c.vstransform),
        loopfilter: int(c.loop_filter),
        fastuvmc: int(c.fast_uv_mc),
        overlap: int(c.overlap),
        quantizer: i32::from(c.quantizer),
        extended_dmv: int(c.extended_dmv),
        // Range mapping scales only the pictures put out (clause 5.6), which Pieria does as it
        // copies them out, as through VA-API; NVDEC keeps them as decoded.
        range_mapy_flag: 0,
        range_mapy: 0,
        range_mapuv_flag: 0,
        range_mapuv: 0,
        rangeredfrm: int(h.range_reduced),
    };
    let (cols, rows) = c.macroblocks();
    Ok(Picture {
        vc1,
        slices,
        offsets,
        macroblocks: [cols, rows],
        reference,
        intra,
    })
}

#[cfg(test)]
mod tests;
