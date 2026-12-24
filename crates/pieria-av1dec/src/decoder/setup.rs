//! What a frame is decoded under ([`Setup`]), gathered from its headers and the reference slots
//! before any of its tiles is read, and what is kept of it for the frames after it
//! ([`Stored`]).

use std::sync::{Arc, OnceLock};

use pieria_av1_tables::quantizer_matrices;
use pieria_core::{Error, Limits};
use pieria_headers::av1::{self as headers, PRIMARY_REF_NONE, SequenceHeader};

use super::frame::grids_fit;
use super::{Decoder, check};
use crate::cdf::Cdfs;
use crate::consts::block;
use crate::error::DecodeError;
use crate::finished::{Finished, Shape};
use crate::frame::{FrameCtx, Mi};
use crate::motion_field::{MotionField, SavedMotion};
use crate::picture::Image;
use crate::plane::Grid;
use crate::pool::Pools;
use crate::restore::LrUnits;
use crate::tile::{Bounds, Scratch};
use crate::tools::Tool;
use crate::util::at;

/// What is kept of a frame while a reference slot, or a frame predicting from it, holds it.
#[derive(Debug)]
pub(crate) struct Stored {
    /// Its samples; `RefUpscaledWidth` and `RefFrameHeight` are its shape's.
    pub(crate) picture: Finished,
    /// `RefMiRows` and `RefMiCols`.
    pub(crate) mi_rows: usize,
    pub(crate) mi_cols: usize,
    /// Whether it is a key frame or an intra-only frame.
    pub(crate) intra: bool,
    /// `SavedOrderHints`: the order hint of each of its reference frames.
    pub(crate) order_hints: [u8; 8],
    /// The CDFs it ended with, for a frame that names it its primary reference: there once the
    /// tile they come from is read. None, if its decoding stopped.
    cdfs: OnceLock<Option<Cdfs>>,
    /// What else reading its tiles left, once they are all read.
    read: OnceLock<Read>,
}

/// What reading a frame's tiles leaves for the frames after it, besides CDFs.
#[derive(Debug, Default)]
pub(crate) struct Read {
    /// `SavedRefFrames` and `SavedMvs`, of each 8x8 block.
    pub(crate) motion: SavedMotion,
    /// `SavedSegmentIds`, a row of `MiCols` after another.
    pub(crate) segment_ids: Vec<u8>,
}

impl Read {
    /// What the frame `f` describes leaves, `mi` being its blocks.
    pub(super) fn of(f: &FrameCtx<'_>, mi: &Grid<Mi>) -> Self {
        let (rows, cols) = (f.mi_rows, f.mi_cols);
        let segmentation = &f.hdr.segmentation;
        let kept = segmentation.segmentation_enabled && !segmentation.segmentation_update_map;
        let segment_ids = if !segmentation.segmentation_enabled {
            // All 0, as they are read where there are none.
            Vec::new()
        } else if kept {
            f.prev_segments.map_or(vec![0; rows * cols], <[u8]>::to_vec)
        } else {
            let mut ids = Vec::with_capacity(rows * cols);
            for row in 0..rows {
                let cells = mi.row(row).iter().take(cols);
                ids.extend(cells.map(|cell| mi.kept().get(cell).segment_id));
            }
            ids
        };
        Self {
            motion: f.save_motion(mi),
            segment_ids,
        }
    }
}

impl Stored {
    /// What is kept of the frame `f` describes, `picture` its samples, but for what reading
    /// its tiles leaves.
    pub(super) fn new(f: &FrameCtx<'_>, picture: Finished) -> Self {
        Self {
            picture,
            mi_rows: f.mi_rows,
            mi_cols: f.mi_cols,
            intra: f.hdr.is_intra(),
            order_hints: f.hdr.order_hints,
            cdfs: OnceLock::new(),
            read: OnceLock::new(),
        }
    }

    /// Its upscaled width and its height.
    pub(crate) fn size(&self) -> [usize; 2] {
        [self.picture.shape.width, self.picture.shape.height]
    }

    /// Keeps the CDFs it ends with, the first given.
    pub(super) fn set_cdfs(&self, cdfs: Cdfs) {
        let _ = self.cdfs.set(Some(cdfs));
    }

    /// Keeps what else reading its tiles left.
    pub(super) fn set_read(&self, read: Read) {
        let _ = self.read.set(read);
    }

    /// Lets go every thread that waits for it, as it won't be decoded to its end.
    pub(super) fn give_up(&self) {
        let _ = self.cdfs.set(None);
        self.read();
        self.picture.give_up();
    }

    /// What reading its tiles left: nothing, for a frame whose decoding stopped.
    pub(crate) fn read(&self) -> &Read {
        self.read.get_or_init(Read::default)
    }
}

/// What a frame is decoded under: its headers, and the frames it refers to.
#[derive(Debug)]
pub(super) struct Setup {
    seq: SequenceHeader,
    pub(super) header: headers::FrameHeader,
    pub(super) tiles: Vec<headers::Tile>,
    qmatrix: Option<Arc<Vec<u8>>>,
    /// The frames `LAST_FRAME` to `ALTREF_FRAME` name.
    refs: [Option<Arc<Stored>>; 7],
    /// The frame named as primary reference frame.
    pub(super) primary: Option<Arc<Stored>>,
    /// The frame decoded before it, which a damaged tile is concealed from.
    pub(super) last: Option<Arc<Stored>>,
    pub(super) limits: Limits,
    pub(super) pools: Pools,
    /// How many of its references the stream never held.
    pub(super) missing: u64,
}

impl Setup {
    /// What the frame's tiles are decoded under, but for its motion field.
    pub(super) fn ctx(&self) -> FrameCtx<'_> {
        let mut f = self.ctx_unread();
        f.prev_segments = self
            .primary
            .as_deref()
            .filter(|p| {
                f.hdr.segmentation.segmentation_enabled
                    && (p.mi_rows, p.mi_cols) == (f.mi_rows, f.mi_cols)
            })
            .map(|p| &p.read().segment_ids[..]);
        f
    }

    /// [`Setup::ctx`] without what comes from reading other frames' tiles.
    pub(super) fn ctx_unread(&self) -> FrameCtx<'_> {
        let qmatrix = self.qmatrix.as_deref().map(|m| &m[..]);
        let mut f = frame_ctx(&self.seq, &self.header, qmatrix);
        for (slot, stored) in f.refs.iter_mut().skip(1).zip(&self.refs) {
            *slot = stored.as_deref();
        }
        f
    }

    /// The motion field, if the frame uses its references' motion vectors.
    pub(super) fn motion_field(&self) -> Result<Option<MotionField>, Error> {
        if !self.header.use_ref_frame_mvs {
            return Ok(None);
        }
        self.ctx_unread()
            .estimate_motion_field(&self.limits)
            .map(Some)
    }

    /// The CDFs the frame starts from: the defaults, or those its primary reference frame
    /// ended with (`load_cdfs`), their symbol counts cleared.
    pub(super) fn start_cdfs(&self) -> Cdfs {
        let saved = self.primary.as_ref().and_then(|p| p.cdfs.get());
        match saved.cloned().flatten() {
            Some(mut cdfs) => {
                cdfs.clear_counts();
                cdfs
            }
            None => Cdfs::new(self.header.quantization.base_q_idx),
        }
    }

    /// Whether the frame ends with the CDFs one of its tiles ends with, not those it starts
    /// from.
    pub(super) fn saves_a_tiles_cdfs(&self) -> bool {
        (0..self.tiles.len()).any(|number| self.saves_cdfs_of(number))
    }

    /// Whether the frame ends with the CDFs tile `number` ends with.
    pub(super) fn saves_cdfs_of(&self, number: usize) -> bool {
        !self.header.disable_frame_end_update_cdf
            && number == usize::from(self.header.tile_info.context_update_tile_id)
    }

    /// The shape the frame is kept in.
    pub(super) fn shape(&self) -> Shape {
        let (size, color) = (&self.header.size, &self.seq.color_config);
        Shape {
            width: size.upscaled_width as usize,
            height: size.frame_height as usize,
            bit_depth: u32::from(color.bit_depth()),
            monochrome: color.mono_chrome,
        }
    }

    /// Whether what it takes from reading other frames is there: CDFs, and segments and motion
    /// if it uses them.
    pub(super) fn ready(&self) -> bool {
        let is_read = |stored: &Option<Arc<Stored>>| {
            let read = stored.as_ref().map(|s| &s.read);
            read.is_none_or(|read| read.get().is_some())
        };
        let cdfs = self.primary.as_ref().map(|p| &p.cdfs);
        cdfs.is_none_or(|cdfs| cdfs.get().is_some())
            && (!self.header.segmentation.segmentation_enabled || is_read(&self.primary))
            && (!self.header.use_ref_frame_mvs || self.refs.iter().all(is_read))
    }

    /// Where tile `number` lies.
    pub(super) fn bounds(&self, number: usize) -> Bounds {
        let info = &self.header.tile_info;
        let tile_cols = usize::from(info.tile_cols).max(1);
        let (row, col) = (number / tile_cols, number % tile_cols);
        Bounds {
            row_start: at(&info.mi_row_starts, row) as usize,
            row_end: at(&info.mi_row_starts, row + 1) as usize,
            col_start: at(&info.mi_col_starts, col) as usize,
            col_end: at(&info.mi_col_starts, col + 1) as usize,
        }
    }
}

/// What the frame of `header` is decoded under.
pub(crate) fn frame_ctx<'a>(
    seq: &'a SequenceHeader,
    header: &'a headers::FrameHeader,
    qmatrix: Option<&'a [u8]>,
) -> FrameCtx<'a> {
    let color = &seq.color_config;
    let big = seq.use_128x128_superblock;
    FrameCtx {
        seq,
        hdr: header,
        bit_depth: u32::from(color.bit_depth()),
        num_planes: usize::from(color.num_planes()),
        sub_x: usize::from(color.subsampling_x),
        sub_y: usize::from(color.subsampling_y),
        mi_rows: header.size.mi_rows as usize,
        mi_cols: header.size.mi_cols as usize,
        sb_size: if big { block::B128X128 } else { block::B64X64 },
        sb4: if big { 32 } else { 16 },
        qmatrix,
        refs: [None; 8],
        motion: None,
        prev_segments: None,
    }
}

impl Decoder {
    /// What the frame `frame` describes is decoded under, `decode` saying what it refers to.
    /// Refuses what this decoder doesn't decode, and a frame past the limits.
    pub(super) fn setup(
        &mut self,
        frame: &headers::Frame,
        decode: &headers::Decode,
    ) -> Result<Setup, DecodeError> {
        let header = &frame.header;
        let Some(seq) = self.stream.sequence().cloned() else {
            return Err(crate::error::unsupported(
                "an AV1 frame with no sequence header",
            ));
        };
        let color = &seq.color_config;
        check(color.bit_depth() > 10, "AV1 at 12 bits")?;
        check(
            !color.mono_chrome && !(color.subsampling_x && color.subsampling_y),
            "AV1 chroma other than 4:2:0",
        )?;
        let limits = self.limits;
        if header.quantization.using_qmatrix && self.qmatrix.is_none() {
            limits.allocation(30 * 3344, 0)?;
            self.qmatrix = Some(Arc::new(quantizer_matrices()));
        }
        fits(&frame_ctx(&seq, header, None), &limits)?;
        self.tools.hit_if(color.bit_depth() == 10, Tool::TenBit);
        self.tools.hit_if(color.mono_chrome, Tool::Monochrome);
        self.tools.hit_if(frame.tiles.len() > 1, Tool::Tiles);
        let format = (u32::from(color.bit_depth()), color.mono_chrome);
        let refs = decode
            .references
            .map(|slots| slots.map(|slot| self.reference(header, slot, format)));
        let missing = refs.iter().flatten().filter(|r| r.is_none()).count();
        Ok(Setup {
            header: header.clone(),
            tiles: frame.tiles.clone(),
            qmatrix: self.qmatrix.clone(),
            refs: refs.unwrap_or_default(),
            primary: self.primary(header, decode),
            last: self.last.clone(),
            limits,
            pools: self.pools.clone(),
            missing: missing as u64,
            seq,
        })
    }

    /// The frame in `slot`, one of `LAST_FRAME` to `ALTREF_FRAME` of an inter frame: none where
    /// the stream never held one, or holds one a conformant stream couldn't predict from (of
    /// another bit depth or chroma format, or more than twice or less than a sixteenth of
    /// the frame's size, 7.11.3.3), which is counted and predicts mid-grey.
    fn reference(
        &self,
        header: &headers::FrameHeader,
        slot: u8,
        format: (u32, bool),
    ) -> Option<Arc<Stored>> {
        let stored = self.slots.get(usize::from(slot))?.clone()?;
        let frame = [header.size.frame_width, header.size.frame_height];
        let shape = stored.picture.shape;
        let mut sizes = stored.size().into_iter().zip(frame.map(|n| n as usize));
        let fits = sizes.all(|(reference, own)| 2 * own >= reference && own <= 16 * reference);
        (fits && (shape.bit_depth, shape.monochrome) == format).then_some(stored)
    }

    /// The frame named as primary reference frame, if there is one and the stream holds it.
    fn primary(
        &self,
        header: &headers::FrameHeader,
        decode: &headers::Decode,
    ) -> Option<Arc<Stored>> {
        if header.primary_ref_frame == PRIMARY_REF_NONE {
            return None;
        }
        let ref_slot = at(&header.ref_frame_idx, usize::from(header.primary_ref_frame));
        let picture = at(&decode.pictures, usize::from(ref_slot))?;
        self.slots.get(usize::from(picture))?.clone()
    }
}

/// Whether everything the frame `f` describes is decoded in is within `limits`, before any of
/// it is made.
fn fits(f: &FrameCtx<'_>, limits: &Limits) -> Result<(), Error> {
    let size = &f.hdr.size;
    grids_fit(f.mi_cols, f.mi_rows, limits)?;
    let (width, height) = (size.frame_width as usize, size.frame_height as usize);
    Image::fits(width, height, f.bit_depth, f.num_planes == 1, limits)?;
    if f.hdr.use_ref_frame_mvs {
        f.motion_field_fits(limits)?;
    }
    LrUnits::new(f, limits)?;
    super::filters::fits(f, limits)?;
    Scratch::fits(f.mi_cols, f.mi_rows, limits)
}
