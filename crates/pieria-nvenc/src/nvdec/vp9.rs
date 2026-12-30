//! Decoding VP9 through NVDEC: [`Vp9Decoder`] runs `pieria-gpu`'s VP9 front end
//! ([`pieria_gpu::decode::vp9::Stream`]), the same as VA-API's VP9 decoder, and takes each step
//! on NVIDIA's decoder. NVDEC reads the compressed header and the tiles itself and keeps the
//! probability contexts: it is given the frame's bytes, the uncompressed header as values
//! (`CUVIDVP9PICPARAMS`) and the surfaces of the frame's three references. The decoder is opened
//! when the first frame comes, for that frame's size; a frame of another size is refused, as
//! NVDEC puts frames out at its surfaces' size (docs/decisions/nvdec.md).

use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::vp9::{Job, SLOTS, Stream, Vp9Step};
use pieria_gpu::decode::{DecodeError, Format, Stats, Step};

use super::handing::{Due, Handing};
use super::{Lending, Sink, check_statuses, unsupported};
use crate::Error;
use crate::ffi::cuvid::{self, VP9_FRAME_BITS, VP9_SEGMENT_BITS, Vp9PicParams, pack, pack_byte};
use crate::sys::{Nvdec, Params, Submission};

/// An open decoder and what it was opened for.
struct Session {
    nvdec: Nvdec,
    format: Format,
    /// Every frame's size: the first's.
    size: [u32; 2],
    /// The surfaces decoded into whose status is still to be read, oldest first.
    unchecked: Vec<u8>,
}

/// Decodes VP9 on an NVIDIA GPU through NVDEC: profile 0, and profile 2 at 10 bits.
pub struct Vp9Decoder {
    limits: Limits,
    stream: Stream,
    steps: Vec<Vp9Step>,
    session: Option<Session>,
    setup: Duration,
    broken: bool,
    handing: Handing,
}

impl Vp9Decoder {
    /// A decoder that opens NVDEC on the CUDA device numbered `device` from 0 when the first
    /// frame comes.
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

    /// What the stream held besides its frames.
    pub fn stats(&self) -> Stats {
        self.stream.stats()
    }

    /// How long opening NVDEC took: loading the driver, the CUDA context and the decoder.
    pub fn setup_time(&self) -> Duration {
        self.setup
    }

    /// Tags the chunks that follow: each frame they show reports the tag ([`Frame::tag`]).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }

    /// Takes the stream's next chunk, a frame or a superframe, and does what it allows, handing
    /// frames shown to `sink` as they come. A frame the driver reports it failed to decode stops
    /// the decoder with [`DecodeError::Failed`].
    pub fn push(&mut self, chunk: &[u8], sink: &mut Sink<'_>) -> Result<(), Error> {
        self.guarded(|d| {
            d.stream.push(chunk, &mut d.steps)?;
            d.run(sink)
        })
    }

    /// Ends the stream, waiting for every frame decoded and checking its status.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Error> {
        self.guarded(|d| {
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
                    let decoded = (&mut s.nvdec, &mut s.unchecked);
                    self.handing.hand_on(decoded, &due, None, sink)?;
                }
                Step::Conceal { .. } => {
                    return Err(DecodeError::Internal("a concealment step in VP9").into());
                }
            }
        }
        Ok(())
    }

    /// Decodes `job`, opening the decoder for it if it is the first, or in place of the one open
    /// if it is a key frame the open one doesn't decode (another size, bit depth or profile): a
    /// key frame refreshes every reference slot, so nothing decoded before it is needed again.
    fn decode(&mut self, job: &Job) -> Result<(), Error> {
        let stale = reopens(self.session.as_ref().map(|s| (s.size, &s.format)), job);
        if stale && let Some(mut old) = self.session.take() {
            check_statuses(&mut old.nvdec, &mut old.unchecked, true)?;
        }
        let session = match self.session.as_mut() {
            Some(session) => session,
            None => {
                let started = Instant::now();
                let session = Session::open(&self.handing, job, &self.limits)?;
                self.setup += started.elapsed();
                self.session.insert(session)
            }
        };
        session.decode(job)
    }
}

impl Session {
    /// Opens NVDEC on `handing`'s device for the stream of `job`, its first frame, refusing a format or
    /// size NVDEC doesn't decode there before creating the decoder.
    fn open(handing: &Handing, job: &Job, limits: &Limits) -> Result<Self, Error> {
        let mut nvdec = Nvdec::open(handing.device)?;
        let depth = job.format.bit_depth;
        let caps = nvdec
            .caps(cuvid::CODEC_VP9, depth)?
            .filter(|c| c.output)
            .ok_or_else(|| unsupported(format!("NVDEC here doesn't decode {depth}-bit VP9")))?;
        let size = job.header.size;
        let surface = size.map(|s| s.next_multiple_of(2));
        let [w, h] = surface;
        limits.allocation(u64::from(w) * u64::from(h) * 3, 0)?;
        let macroblocks = u64::from(w.div_ceil(16)) * u64::from(h.div_ceil(16));
        let ([min_w, min_h], [max_w, max_h]) = (caps.min, caps.max);
        if w > max_w || h > max_h || macroblocks > u64::from(caps.max_macroblocks) {
            return Err(unsupported(format!(
                "a {w}x{h} frame is larger than NVDEC here decodes, {max_w}x{max_h}"
            )));
        }
        if w < min_w || h < min_h {
            return Err(unsupported(format!(
                "a {w}x{h} frame is below NVDEC's smallest here, {min_w}x{min_h}"
            )));
        }
        let target = handing.target((([0, 0], size), depth), limits)?;
        nvdec.create(cuvid::CODEC_VP9, depth, (surface, SLOTS), target)?;
        Ok(Self {
            nvdec,
            format: Format {
                coded_extent: surface,
                ..job.format
            },
            size,
            unchecked: Vec::new(),
        })
    }

    /// Whether the decoder was made for `job`'s size, bit depth and profile ([`fits`]).
    fn fits(&self, job: &Job) -> bool {
        fits(self.size, &self.format, job)
    }

    fn decode(&mut self, job: &Job) -> Result<(), Error> {
        if !self.fits(job) {
            let ([w, h], [fw, fh]) = (job.header.size, self.size);
            let (d, fd) = (job.format.bit_depth, self.format.bit_depth);
            return Err(unsupported(format!(
                "a {w}x{h} {d}-bit inter frame after {fw}x{fh} {fd}-bit frames (NVDEC puts \
                 frames of another size out scaled, and decodes one format a decoder)"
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
            slices: 1,
            offsets: &[0],
            codec: Params::Vp9(Box::new(p.vp9)),
        })?;
        self.unchecked.push(job.slot);
        Ok(())
    }
}

/// Whether a decoder made for frames of `size` in `format` decodes `job`: the same size, bit
/// depth and profile.
pub(crate) fn fits(size: [u32; 2], format: &Format, job: &Job) -> bool {
    job.header.size == size
        && job.format.bit_depth == format.bit_depth
        && job.format.profile_idc == format.profile_idc
}

/// Whether the decoder open, made for frames of the size and format given, is to be replaced
/// by one made for `job`: where it doesn't decode `job` and `job` is a key frame, which needs
/// nothing decoded before it. Without a decoder open, one is simply made.
pub(crate) fn reopens(open: Option<([u32; 2], &Format)>, job: &Job) -> bool {
    open.is_some_and(|(size, format)| !fits(size, format, job) && job.header.key_frame)
}

/// One frame for NVDEC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) vp9: Vp9PicParams,
    /// The frame's width and height in 16x16 blocks.
    pub(crate) macroblocks: [u32; 2],
    /// Whether it is stored in a reference slot, and whether it is intra coded.
    pub(crate) reference: bool,
    pub(crate) intra: bool,
}

/// Checks `job` against NVDEC's surfaces and gives what NVDEC takes for it, without a GPU.
pub(crate) fn picture(job: &Job) -> Result<Picture, Error> {
    let h = &job.header;
    // An intra frame names no reference: its fields stay 0, which NVDEC doesn't read then.
    let names = job.names.unwrap_or_default();
    let outside = job
        .names
        .is_some_and(|n| n.iter().any(|&s| s >= SLOTS || s == job.slot));
    if job.slot >= SLOTS || outside {
        return Err(Error::Driver("a VP9 frame naming a surface it can't"));
    }
    if job.names.is_none() != h.intra() {
        return Err(Error::Driver("a VP9 inter frame without its references"));
    }
    let on = u32::from;
    let seg = &h.segmentation;
    let lf = &h.loop_filter;
    let q = &h.quantization;
    let [last, golden, altref] = names;
    let [width, height] = h.size;
    let [sub_x, sub_y] = h.color.subsampling;
    let depth = h.color.bit_depth.saturating_sub(8);
    let frame_bits = pack(
        &[
            u32::from(h.profile),
            u32::from(h.frame_context_idx),
            on(!h.key_frame),
            on(h.show_frame),
            on(h.error_resilient_mode),
            on(h.frame_parallel_decoding_mode),
            on(sub_x),
            on(sub_y),
            on(h.intra_only),
            on(h.allow_high_precision_mv),
            on(h.refresh_frame_context),
            0,
        ],
        &VP9_FRAME_BITS,
    );
    let vp9 = Vp9PicParams {
        width,
        height,
        last_ref_idx: last,
        golden_ref_idx: golden,
        alt_ref_idx: altref,
        color_space: h.color.color_space,
        frame_bits: u16::try_from(frame_bits).unwrap_or(0),
        ref_frame_sign_bias: h.ref_frame_sign_bias.map(u8::from),
        bit_depth_minus8_luma: depth,
        bit_depth_minus8_chroma: depth,
        loop_filter_level: lf.level,
        loop_filter_sharpness: lf.sharpness,
        mode_ref_lf_enabled: u8::from(lf.delta_enabled),
        log2_tile_columns: h.tile_cols_log2,
        log2_tile_rows: h.tile_rows_log2,
        segment_bits: pack_byte(
            &[
                on(seg.enabled),
                on(seg.update_map),
                on(seg.temporal_update),
                on(seg.abs_or_delta_update),
                0,
            ],
            &VP9_SEGMENT_BITS,
        ),
        segment_feature_enable: seg.feature_enabled.map(|f| f.map(u8::from)),
        segment_feature_data: seg.feature_data,
        mb_segment_tree_probs: seg.tree_probs,
        segment_pred_probs: seg.pred_probs,
        qp_y_ac: i32::from(q.base_q_idx),
        qp_y_dc: i32::from(q.delta_q_y_dc),
        qp_ch_dc: i32::from(q.delta_q_uv_dc),
        qp_ch_ac: i32::from(q.delta_q_uv_ac),
        active_ref_idx: names.map(u32::from),
        reset_frame_context: u32::from(h.reset_frame_context),
        mcomp_filter_type: u32::from(h.interpolation_filter),
        // Signed deltas in unsigned fields: their two's complement.
        mb_ref_lf_delta: lf.ref_deltas.map(|d| i32::from(d) as u32),
        mb_mode_lf_delta: lf.mode_deltas.map(|d| i32::from(d) as u32),
        frame_tag_size: h.uncompressed_size,
        offset_to_dct_parts: u32::from(h.compressed_size),
        ..Vp9PicParams::default()
    };
    Ok(Picture {
        vp9,
        macroblocks: h.size.map(|s| s.div_ceil(16)),
        reference: h.refresh_frame_flags != 0,
        intra: h.intra(),
    })
}

#[cfg(test)]
mod tests;
