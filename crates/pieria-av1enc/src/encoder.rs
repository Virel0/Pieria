//! The encoder: settings, pictures in, temporal units and reconstructions out.

mod apart;
mod tiled;
mod wavefront;

use std::sync::Mutex;

use pieria_core::{Error, Limits, Threads};

use crate::cdef;
use crate::cdf::Cdfs;
use crate::deblock::{self, Area, LoopFilter};
use crate::forward::Forward;
use crate::frame::{FrameState, Grid, SB4};
use crate::inter::Reference;
use crate::obu::{self, Stream, fits_one_tile, kind};
use crate::parallel;
use crate::plane::{Band, Plane, Samples};
use crate::preset::Preset;
use crate::restore;
use crate::tiles::{Layout, Tiling};
use crate::tools::{Filters, Tools};

/// What to encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The pictures' width in luma samples, 1 to 65536 (the sequence header's 16 bits): at
    /// most 4096 for one tile ([`Encoder::new`]), past it with more tiles ([`Encoder::tiled`]).
    pub width: u32,
    /// Their height, 1 to 65536, with `width × height` at most 4096 × 2304 in one tile
    /// ([`Encoder::new`]); larger frames need more tiles ([`Encoder::tiled`]).
    pub height: u32,
    /// 8 or 10.
    pub bit_depth: u8,
    /// `base_q_idx`, 1 (finest) to 255 (coarsest); 0, lossless, isn't supported.
    pub quantizer: u8,
}

/// A 4:2:0 picture: three planes of samples, each by rows without padding, the chroma planes
/// half the luma size rounded up. Samples are at most `2^bit_depth - 1`.
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    /// The luma plane, `width × height` samples.
    pub y: &'a [u16],
    /// The Cb plane, `⌈width / 2⌉ × ⌈height / 2⌉` samples.
    pub u: &'a [u16],
    /// The Cr plane, the size of `u`.
    pub v: &'a [u16],
}

/// A coded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    /// A temporal unit in the low overhead format (5.2): a temporal delimiter, the sequence
    /// header, and a frame OBU, or with several tile groups a frame header OBU and a tile group
    /// OBU for each.
    pub data: Vec<u8>,
    /// The picture as a decoder reconstructs it, planes laid out as [`Picture`]'s.
    pub reconstruction: [Vec<u16>; 3],
    /// The frame's `base_q_idx`: the quantizer asked for, or a coarser one if the frame had
    /// to be coded again to stay within its byte bound.
    pub quantizer: u8,
}

/// Encodes pictures as AV1 key frames, or as inter frames predicting from the reconstruction
/// of an earlier one ([`crate::Gop`] keeps the order).
#[derive(Debug, Clone)]
pub struct Encoder {
    settings: Settings,
    forward: Forward,
    tools: Tools,
    /// How frames are split into tiles.
    layout: Layout,
    /// The `seq_level_idx` the sequence header claims.
    level: u32,
    /// How many threads a frame is coded on.
    threads: Threads,
    /// How hard the search works.
    preset: Preset,
}

/// What an inter frame predicts from: the reconstruction of the frame before and, where the
/// tiling carries CDFs, the CDFs that frame saved.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Previous<'a> {
    /// The reconstruction, as [`Encoded`] gives it.
    pub(crate) planes: &'a [Vec<u16>; 3],
    /// The CDFs the frame saved (its context update tile's), if they carry.
    pub(crate) cdfs: Option<&'a Cdfs>,
}

impl Encoder {
    /// An encoder for `settings`, coding each frame as one tile; refused if one tile can't
    /// hold the frame (see [`Encoder::tiled`]) or as [`Encoder::tiled`] refuses.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        if !fits_one_tile(settings.width, settings.height) {
            return Err(Error::Unsupported {
                at: 0,
                what: "AV1 frames larger than one tile, or over 65536 tall",
            });
        }
        Self::tiled(settings, &Tiling::default(), limits)
    }

    /// An encoder for `settings` splitting each frame into tiles as `tiling` says, refused for
    /// a tiling the frame can't take, or if its largest allocation would pass `limits`'
    /// `max_allocation`: a frame's bytes, held to [`obu::max_frame_bytes`], or a luma plane
    /// extended to whole superblocks, 2 bytes a sample, whichever is larger.
    pub fn tiled(settings: Settings, tiling: &Tiling, limits: &Limits) -> Result<Self, Error> {
        let Settings {
            width,
            height,
            bit_depth,
            quantizer,
        } = settings;
        if width == 0 || height == 0 || !(bit_depth == 8 || bit_depth == 10) || quantizer == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "AV1 encoder settings",
            });
        }
        if width > 1 << 16 || height > 1 << 16 {
            return Err(Error::Unsupported {
                at: 0,
                what: "AV1 frames larger than one tile, or over 65536 tall",
            });
        }
        // The temporal unit holds the frame's OBUs and at most 64 bytes of other OBUs; the
        // tiles' buffers and the OBUs' payloads are smaller.
        let plane = u64::from(width.div_ceil(64) * 64) * u64::from(height.div_ceil(64) * 64) * 2;
        limits.allocation(plane.max(obu::max_frame_bytes(width, height) + 64), 0)?;
        let layout = Layout::new(width, height, tiling)?;
        Ok(Self {
            settings,
            forward: Forward::new(),
            tools: Tools::NONE,
            level: obu::level_of(width, height, &layout),
            layout,
            threads: Threads::ONE,
            preset: Preset::SLOWEST,
        })
    }

    /// The encoder with the in-loop filters of `tools` on and the rest off (none are, at
    /// first).
    pub fn with_tools(mut self, tools: Tools) -> Self {
        self.tools = tools;
        self
    }

    /// The encoder coding each frame on up to `threads` threads: its tiles searched and written
    /// in parallel, and the CDEF and loop restoration choices measured so. With
    /// [`Threads::ONE`], the default, no thread is started. Every count codes the same stream.
    pub fn with_threads(mut self, threads: Threads) -> Self {
        self.threads = threads;
        self
    }

    /// The encoder searching as hard as `preset` says: [`Preset::SLOWEST`], every choice
    /// tried, at first; [`Preset::default`] is what an app wants.
    pub fn with_preset(mut self, preset: Preset) -> Self {
        self.preset = preset;
        self
    }

    /// The in-loop filters frames use.
    pub fn tools(&self) -> Tools {
        self.tools
    }

    /// The settings frames are coded with.
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Whether each frame's CDFs carry to the next.
    pub(crate) fn carries_cdfs(&self) -> bool {
        self.layout.carry
    }

    fn stream(&self) -> Stream {
        Stream {
            width: self.settings.width,
            height: self.settings.height,
            bit_depth: self.settings.bit_depth,
        }
    }

    /// The sequence header OBU, as an AV1 configuration record's `configOBUs` carry it.
    pub fn sequence_header(&self) -> Vec<u8> {
        let mut out = Vec::new();
        obu::obu(
            kind::SEQUENCE_HEADER,
            &obu::sequence_header_at(&self.stream(), self.tools, self.level),
            &mut out,
        );
        out
    }

    /// The AV1 configuration record MP4's `av1C` box and Matroska's `CodecPrivate` hold (AV1
    /// Codec ISO Media File Format Binding, 2.3.3): marker and version, the sequence header's
    /// profile, level, tier, bit depth and chroma format, no presentation delay, and the
    /// sequence header OBU as its `configOBUs`.
    pub fn config_record(&self) -> Vec<u8> {
        let high_bitdepth = u8::from(self.settings.bit_depth > 8);
        let level = self.level as u8;
        // seq_profile 0 and seq_level_idx_0 as the sequence header has it; seq_tier_0 0,
        // high_bitdepth, twelve_bit 0, monochrome 0, chroma_subsampling_x and _y 1,
        // chroma_sample_position 0 (unknown).
        let mut out = vec![0x81, level & 0x1f, (high_bitdepth << 6) | 0b1100, 0];
        out.extend_from_slice(&self.sequence_header());
        out
    }

    /// Encodes `picture` as a key frame. A frame whose OBUs would be more than
    /// [`obu::max_frame_bytes`] is coded again at coarser quantizers, then if need be without
    /// coefficients, so no frame breaks its level's least compression ratio.
    pub fn encode(&self, picture: &Picture<'_>) -> Result<Encoded, Error> {
        Ok(self.encode_at(picture, None, self.settings.quantizer)?.0)
    }

    /// Encodes `picture` as an inter frame predicting from `reference`, which must be the
    /// reconstruction of the frame a decoder decoded just before (as [`Encoded`] gives it):
    /// the frame refreshes reference slot 0 only, and every reference it names is slot 0, which
    /// the frame before refreshed. It starts from the default CDFs. Its bytes are held to the
    /// same bound as a key frame's.
    pub fn encode_inter(
        &self,
        picture: &Picture<'_>,
        reference: &[Vec<u16>; 3],
    ) -> Result<Encoded, Error> {
        let previous = Previous {
            planes: reference,
            cdfs: None,
        };
        Ok(self
            .encode_at(picture, Some(previous), self.settings.quantizer)?
            .0)
    }

    /// Encodes `picture` as [`Encoder::encode`] does, or as [`Encoder::encode_inter`] does
    /// from `previous` (and its CDFs, if they carry), at `quantizer` (1 to 255) in place of the
    /// settings' one; with the CDFs the frame saves for the next.
    pub(crate) fn encode_at(
        &self,
        picture: &Picture<'_>,
        previous: Option<Previous<'_>>,
        quantizer: u8,
    ) -> Result<(Encoded, Cdfs), Error> {
        let Some(previous) = previous else {
            return self.code(picture, None, quantizer.max(1));
        };
        let (w, h) = (self.settings.width, self.settings.height);
        let reference =
            Reference::new(previous.planes, w as usize, h as usize).ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder reference planes",
            })?;
        let from = (reference, previous.cdfs.filter(|_| self.layout.carry));
        self.code(picture, Some(from), quantizer.max(1))
    }

    /// Codes `picture` as a key frame, or an inter frame from a reference (and its CDFs), at
    /// `quantizer` or coarser ones until it fits.
    fn code(
        &self,
        picture: &Picture<'_>,
        from: Option<(Reference<'_>, Option<&Cdfs>)>,
        quantizer: u8,
    ) -> Result<(Encoded, Cdfs), Error> {
        let from = from.as_ref().map(|(r, c)| (r, *c));
        let mut qindex = quantizer;
        loop {
            if let Some(coded) = self.attempt(picture, qindex, true, from)? {
                return Ok(coded);
            }
            if qindex == u8::MAX {
                break;
            }
            qindex = qindex.saturating_add((qindex / 2).max(32));
        }
        self.attempt(picture, u8::MAX, false, from)?
            .ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a frame without coefficients past its byte bound",
            })
    }

    /// Codes `picture` at `qindex`, with coefficients if `coefficients`, as an inter frame if
    /// there is a reference to predict `from`; none if the frame's OBUs would be more than its
    /// bound.
    fn attempt(
        &self,
        picture: &Picture<'_>,
        qindex: u8,
        coefficients: bool,
        from: Option<(&Reference<'_>, Option<&Cdfs>)>,
    ) -> Result<Option<(Encoded, Cdfs)>, Error> {
        let mut frame = self.frame(picture, qindex)?;
        let reference = from.map(|(r, _)| r);
        let threads = self.threads.get();
        let searched = tiled::search(
            &mut frame,
            (&self.layout, threads, self.preset.effort()),
            &self.forward,
            coefficients,
            reference,
        );
        let filters = self.filter(&mut frame)?;
        let stream = self.stream();
        let bound = obu::max_frame_bytes(stream.width, stream.height);
        let bound = usize::try_from(bound).unwrap_or(usize::MAX);
        let cdfs = match from.and_then(|(_, c)| c) {
            Some(saved) => saved.loaded(),
            None => Cdfs::new(qindex),
        };
        let coding = tiled::Coding {
            frame: &frame,
            layout: &self.layout,
            filters: &filters,
            cdfs: &cdfs,
            bound,
            inter: reference.is_some(),
            carried: from.is_some_and(|(_, c)| c.is_some()),
            threads,
        };
        let Some((frame_obus, saved)) = coding.write(&searched)? else {
            return Ok(None);
        };
        let sequence_header = obu::sequence_header_at(&stream, self.tools, self.level);
        let mut data = Vec::with_capacity(frame_obus.len() + sequence_header.len() + 8);
        obu::obu(kind::TEMPORAL_DELIMITER, &[], &mut data);
        obu::obu(kind::SEQUENCE_HEADER, &sequence_header, &mut data);
        data.extend_from_slice(&frame_obus);
        let encoded = Encoded {
            data,
            reconstruction: std::array::from_fn(|plane| crop(&frame, plane)),
            quantizer: qindex,
        };
        Ok(Some((encoded, saved)))
    }

    /// Chooses the in-loop filters' parameters for `frame`, whose blocks are all decided and
    /// reconstructed, and filters its reconstruction with them as a decoder will; with CDEF,
    /// also the set of strengths of each 64 × 64 block, and with loop restoration each unit's
    /// filter, which the tile codes. Refused if a thread of the deblocking filter stopped
    /// part of the way.
    fn filter(&self, frame: &mut FrameState) -> Result<Filters, Error> {
        let lf = if self.tools.deblock && self.preset.effort().fast {
            deblock::by_quantizer(frame.qindex)
        } else if self.tools.deblock {
            deblock::choose_to(frame, self.preset.effort().deblock_step)
        } else {
            LoopFilter::default()
        };
        let area = Area::of(frame);
        if !deblock::apply_on(&mut frame.recon, &frame.grid, area, lf, self.threads.get()) {
            return Err(Error::Thread);
        }
        let mut filters = Filters {
            lf,
            ..Filters::default()
        };
        let deblocked = self.tools.restoration.then(|| frame.recon.clone());
        if self.tools.cdef {
            let effort = self.preset.effort();
            let (params, chosen) = cdef::choose_on(frame, self.threads.get(), &effort);
            let with = (&params, &chosen);
            let threads = self.threads.get();
            frame.recon = cdef::apply_on(&frame.recon, &frame.grid, area, with, threads)
                .ok_or(Error::Thread)?;
            filters.cdef = Some((params, chosen));
        }
        if let Some(deblocked) = deblocked {
            let work = (self.threads.get(), &self.preset.effort());
            let lr = restore::choose_on(frame, &deblocked, &frame.recon, work);
            frame.recon = restore::apply(&deblocked, &frame.recon, area, &lr);
            filters.lr = Some(lr);
        }
        Ok(filters)
    }

    /// The frame state for `picture`: its planes extended to whole superblocks.
    fn frame(&self, picture: &Picture<'_>, qindex: u8) -> Result<FrameState, Error> {
        let Settings {
            width,
            height,
            bit_depth,
            ..
        } = self.settings;
        let (width, height) = (width as usize, height as usize);
        let mi_cols = 2 * width.div_ceil(8);
        let mi_rows = 2 * height.div_ceil(8);
        let (padded_w, padded_h) = (mi_cols.div_ceil(SB4) * 64, mi_rows.div_ceil(SB4) * 64);
        let max = (1u16 << bit_depth) - 1;
        let planes = [picture.y, picture.u, picture.v];
        let sizes: [(usize, usize); 3] = std::array::from_fn(|plane| {
            let sub = usize::from(plane > 0);
            (width.div_ceil(1 << sub), height.div_ceil(1 << sub))
        });
        let invalid = Error::Invalid {
            at: 0,
            what: "AV1 encoder picture planes",
        };
        if planes
            .iter()
            .zip(&sizes)
            .any(|(p, (w, h))| p.len() != w * h)
        {
            return Err(invalid);
        }
        let plane =
            |plane: usize| Plane::new(padded_w >> (plane.min(1)), padded_h >> (plane.min(1)), 0);
        let mut source: [Plane; 3] = std::array::from_fn(plane);
        let recon: [Plane; 3] = std::array::from_fn(plane);
        // Each plane is copied in by bands of rows, a superblock tall, on every thread.
        let mut jobs = Vec::new();
        for (plane, p) in source.iter_mut().enumerate() {
            let tall = 64 >> plane.min(1);
            for (n, band) in p.bands_mut(tall, tall).into_iter().enumerate() {
                jobs.push(Mutex::new(Some((plane, n * tall, band))));
            }
        }
        let copied = parallel::map(jobs.len(), self.threads.get(), |i| {
            let (plane, top, mut band) = jobs.get(i).and_then(|job| job.lock().ok()?.take())?;
            let (samples, &size) = (planes.get(plane)?, sizes.get(plane)?);
            Some(copy_in(
                &mut band,
                samples,
                size,
                (top, 64 >> plane.min(1)),
                max,
            ))
        });
        drop(jobs);
        if copied.contains(&None) {
            return Err(Error::Thread);
        }
        if copied.contains(&Some(false)) {
            return Err(invalid);
        }
        Ok(FrameState {
            bit_depth,
            qindex,
            width,
            height,
            mi_cols,
            mi_rows,
            source,
            recon,
            grid: Grid::new(mi_cols, mi_rows),
        })
    }
}

/// Copies rows `top` to `top + tall` of a plane of `w` × `h` `samples` into `band`, which
/// holds them: past the plane's right and bottom edges, its last column and row again.
/// Gives whether every sample is at most `max`.
fn copy_in(
    band: &mut Band<'_>,
    samples: &[u16],
    (w, h): (usize, usize),
    (top, tall): (usize, usize),
    max: u16,
) -> bool {
    let mut fine = true;
    for y in top..top + tall {
        let from = y.min(h - 1) * w;
        let line = samples.get(from..from + w).unwrap_or(&[]);
        fine &= line.iter().all(|&s| s <= max);
        let last = line.last().copied().unwrap_or(0);
        let dst = band.row_mut(0, y, usize::MAX);
        let n = line.len().min(dst.len());
        let (inside, past) = dst.split_at_mut(n);
        inside.copy_from_slice(line.get(..n).unwrap_or(&[]));
        past.fill(last);
    }
    fine
}

/// The visible part of `plane` of the reconstruction, by rows.
fn crop(frame: &FrameState, plane: usize) -> Vec<u16> {
    let (w, h) = frame.visible(plane);
    let mut out = Vec::with_capacity(w * h);
    if let Some(p) = frame.recon.get(plane) {
        for y in 0..h {
            out.extend_from_slice(p.row(0, y, w));
        }
    }
    out
}
