//! The encoder: settings, pictures in, temporal units and reconstructions out.

use pieria_core::{Error, Limits};

use crate::cdef;
use crate::coeffs::Frame;
use crate::deblock::{self, Area, LoopFilter};
use crate::forward::Forward;
use crate::frame::{Decoded, FrameState, Grid, SB4};
use crate::inter::Reference;
use crate::obu::{self, Stream, fits_one_tile, kind};
use crate::plane::Plane;
use crate::restore;
use crate::search::Search;
use crate::tools::{Filters, Tools};
use crate::write::TileWriter;

/// What to encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The pictures' width in luma samples, 1 to 4096.
    pub width: u32,
    /// Their height, 1 to 65536 (the sequence header's 16 bits), with `width × height` at most
    /// 4096 × 2304 (one tile).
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
    /// header, and a frame OBU.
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
}

impl Encoder {
    /// An encoder for `settings`, refused if its largest allocation would pass `limits`'
    /// `max_allocation`: a frame's bytes, held to [`obu::max_frame_bytes`], or a luma plane
    /// extended to whole superblocks, 2 bytes a sample, whichever is larger.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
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
        if !fits_one_tile(width, height) || height > 1 << 16 {
            return Err(Error::Unsupported {
                at: 0,
                what: "AV1 frames larger than one tile, or over 65536 tall",
            });
        }
        // The temporal unit holds the frame OBU and at most 64 bytes of other OBUs; the tile's
        // buffer and the frame OBU's payload are smaller.
        let plane = u64::from(width.div_ceil(64) * 64) * u64::from(height.div_ceil(64) * 64) * 2;
        limits.allocation(plane.max(obu::max_frame_bytes(width, height) + 64), 0)?;
        Ok(Self {
            settings,
            forward: Forward::new(),
            tools: Tools::NONE,
        })
    }

    /// The encoder with the in-loop filters of `tools` on and the rest off (none are, at
    /// first).
    pub fn with_tools(mut self, tools: Tools) -> Self {
        self.tools = tools;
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
            &obu::sequence_header(&self.stream(), self.tools),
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
        let level = obu::level(self.settings.width, self.settings.height) as u8;
        // seq_profile 0 and seq_level_idx_0 as the sequence header has it; seq_tier_0 0,
        // high_bitdepth, twelve_bit 0, monochrome 0, chroma_subsampling_x and _y 1,
        // chroma_sample_position 0 (unknown).
        let mut out = vec![0x81, level & 0x1f, (high_bitdepth << 6) | 0b1100, 0];
        out.extend_from_slice(&self.sequence_header());
        out
    }

    /// Encodes `picture` as a key frame. A frame whose OBU would be more than
    /// [`obu::max_frame_bytes`] is coded again at coarser quantizers, then if need be without
    /// coefficients, so no frame breaks its level's least compression ratio.
    pub fn encode(&self, picture: &Picture<'_>) -> Result<Encoded, Error> {
        self.code(picture, None, self.settings.quantizer)
    }

    /// Encodes `picture` as an inter frame predicting from `reference`, which must be the
    /// reconstruction of the frame a decoder decoded just before (as [`Encoded`] gives it):
    /// the frame refreshes reference slot 0 only, and every reference it names is slot 0, which
    /// the frame before refreshed. Its bytes are held to the same bound as a key frame's.
    pub fn encode_inter(
        &self,
        picture: &Picture<'_>,
        reference: &[Vec<u16>; 3],
    ) -> Result<Encoded, Error> {
        self.encode_at(picture, Some(reference), self.settings.quantizer)
    }

    /// Encodes `picture` as [`Encoder::encode`] does, or as [`Encoder::encode_inter`] does
    /// from `reference`, at `quantizer` (1 to 255) in place of the settings' one.
    pub(crate) fn encode_at(
        &self,
        picture: &Picture<'_>,
        reference: Option<&[Vec<u16>; 3]>,
        quantizer: u8,
    ) -> Result<Encoded, Error> {
        let Some(reference) = reference else {
            return self.code(picture, None, quantizer.max(1));
        };
        let (w, h) = (self.settings.width, self.settings.height);
        let reference =
            Reference::new(reference, w as usize, h as usize).ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder reference planes",
            })?;
        self.code(picture, Some(&reference), quantizer.max(1))
    }

    /// Codes `picture` as a key frame, or an inter frame from `reference`, at `quantizer` or
    /// coarser ones until it fits.
    fn code(
        &self,
        picture: &Picture<'_>,
        reference: Option<&Reference<'_>>,
        quantizer: u8,
    ) -> Result<Encoded, Error> {
        let mut qindex = quantizer;
        loop {
            if let Some(coded) = self.attempt(picture, qindex, true, reference)? {
                return Ok(coded);
            }
            if qindex == u8::MAX {
                break;
            }
            qindex = qindex.saturating_add((qindex / 2).max(32));
        }
        self.attempt(picture, u8::MAX, false, reference)?
            .ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a frame without coefficients past its byte bound",
            })
    }

    /// Codes `picture` at `qindex`, with coefficients if `coefficients`; none if the frame's
    /// OBU would be more than its bound.
    fn attempt(
        &self,
        picture: &Picture<'_>,
        qindex: u8,
        coefficients: bool,
        reference: Option<&Reference<'_>>,
    ) -> Result<Option<Encoded>, Error> {
        let mut frame = self.frame(picture, qindex)?;
        let mut nodes = Vec::new();
        let (cols, rows) = (frame.mi_cols, frame.mi_rows);
        {
            let mut search = Search::new(&mut frame, &self.forward, coefficients, reference);
            for r in (0..rows).step_by(SB4) {
                for c in (0..cols).step_by(SB4) {
                    nodes.push((r, c, search.superblock(r, c)));
                }
            }
        }
        let filters = self.filter(&mut frame);
        let stream = self.stream();
        let bound = obu::max_frame_bytes(stream.width, stream.height);
        let bound = usize::try_from(bound).unwrap_or(usize::MAX);
        let inter = reference.is_some();
        let mut tile = TileWriter::new(
            &frame.grid,
            Frame {
                mi_cols: cols,
                mi_rows: rows,
                qindex,
            },
            bound,
            inter,
        );
        if let Some((cdef, choices)) = &filters.cdef {
            tile = tile.with_cdef(cdef.bits, choices);
        }
        if let Some(lr) = &filters.lr {
            tile = tile.with_restoration(lr, Area::of(&frame));
        }
        for (r, c, node) in &nodes {
            if *c == 0 {
                tile.new_row();
            }
            tile.superblock(node, *r, *c)?;
        }
        let Some(tile) = tile.finish() else {
            return Ok(None);
        };
        let payload = if inter {
            obu::inter_frame(&stream, qindex, &filters, &tile)
        } else {
            obu::frame(&stream, qindex, &filters, &tile)
        };
        let sequence_header = obu::sequence_header(&stream, self.tools);
        let mut data = Vec::with_capacity(payload.len() + sequence_header.len() + 24);
        obu::obu(kind::TEMPORAL_DELIMITER, &[], &mut data);
        obu::obu(kind::SEQUENCE_HEADER, &sequence_header, &mut data);
        let before = data.len();
        obu::obu(kind::FRAME, &payload, &mut data);
        if data.len() - before > bound {
            return Ok(None);
        }
        Ok(Some(Encoded {
            data,
            reconstruction: std::array::from_fn(|plane| crop(&frame, plane)),
            quantizer: qindex,
        }))
    }

    /// Chooses the in-loop filters' parameters for `frame`, whose blocks are all decided and
    /// reconstructed, and filters its reconstruction with them as a decoder will; with CDEF,
    /// also the set of strengths of each 64 × 64 block, and with loop restoration each unit's
    /// filter, which the tile codes.
    fn filter(&self, frame: &mut FrameState) -> Filters {
        let lf = if self.tools.deblock {
            deblock::choose(frame)
        } else {
            LoopFilter::default()
        };
        let area = Area::of(frame);
        deblock::apply(&mut frame.recon, &frame.grid, area, lf);
        let mut filters = Filters {
            lf,
            ..Filters::default()
        };
        let deblocked = self.tools.restoration.then(|| frame.recon.clone());
        if self.tools.cdef {
            let (params, chosen) = cdef::choose(frame);
            frame.recon = cdef::apply(&frame.recon, &frame.grid, area, &params, &chosen);
            filters.cdef = Some((params, chosen));
        }
        if let Some(deblocked) = deblocked {
            let lr = restore::choose(frame, &deblocked, &frame.recon);
            frame.recon = restore::apply(&deblocked, &frame.recon, area, &lr);
            filters.lr = Some(lr);
        }
        filters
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
        let mut source: [Plane; 3] = Default::default();
        let mut recon: [Plane; 3] = Default::default();
        for (plane, samples) in [picture.y, picture.u, picture.v].into_iter().enumerate() {
            let sub = usize::from(plane > 0);
            let (w, h) = (width.div_ceil(1 << sub), height.div_ceil(1 << sub));
            if samples.len() != w * h || samples.iter().any(|&s| s > max) {
                return Err(Error::Invalid {
                    at: 0,
                    what: "AV1 encoder picture planes",
                });
            }
            let (pw, ph) = (padded_w >> sub, padded_h >> sub);
            let mut p = Plane::new(pw, ph, 0);
            for y in 0..ph {
                let line = samples
                    .get(y.min(h - 1) * w..(y.min(h - 1) + 1) * w)
                    .unwrap_or(&[]);
                let last = line.last().copied().unwrap_or(0);
                for (x, dst) in p.row_mut(0, y, pw).iter_mut().enumerate() {
                    *dst = line.get(x).copied().unwrap_or(last);
                }
            }
            if let (Some(s), Some(r)) = (source.get_mut(plane), recon.get_mut(plane)) {
                *s = p;
                *r = Plane::new(pw, ph, 0);
            }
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
            decoded: Decoded::default(),
        })
    }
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
