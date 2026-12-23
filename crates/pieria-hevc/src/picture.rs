//! Pictures: the one being decoded ([`Current`]), with what its blocks leave for their
//! neighbours and for the loop filters, and a finished one kept for reference and output
//! ([`Picture`]).
//!
//! Samples are held as 16-bit values at every bit depth, planes apart, so one code path
//! serves 8 and 10 bits; a finished picture is never written again, and is shared by
//! reference count with the pictures that predict from it.

use pieria_core::{Error, Limits};

use crate::layout::Layout;
use crate::plane::{Grid, Plane};

/// The motion of a prediction block: a vector and a reference index for each list, the index
/// negative where the list isn't used. Intra blocks use neither list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Motion {
    pub(crate) mv: [[i16; 2]; 2],
    pub(crate) ref_idx: [i8; 2],
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            mv: [[0; 2]; 2],
            ref_idx: [-1; 2],
        }
    }
}

impl Motion {
    /// `PredFlagLX`.
    #[inline]
    pub(crate) fn uses(&self, list: usize) -> bool {
        self.ref_idx.get(list).is_some_and(|&r| r >= 0)
    }

    /// The vector and reference index of `list`.
    #[inline]
    pub(crate) fn of(&self, list: usize) -> ([i16; 2], usize) {
        (
            self.mv.get(list).copied().unwrap_or_default(),
            self.ref_idx.get(list).map_or(0, |&r| r.max(0) as usize),
        )
    }
}

/// What a 4x4 block's coding unit and transform unit leave for later blocks and the filters.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Cell {
    /// [`Cell::INTRA`] and the other flags, with `CtDepth` in bits 4 and 5.
    pub(crate) flags: u8,
    /// `QpY`.
    pub(crate) qp: i8,
    /// `IntraPredModeY`; DC for blocks that aren't intra predicted.
    pub(crate) intra_mode: u8,
    /// Which of its sides the deblocking filter takes as edges ([`Cell::LEFT`] and the rest).
    pub(crate) edges: u8,
}

impl Cell {
    /// `CuPredMode` is `MODE_INTRA`.
    pub(crate) const INTRA: u8 = 1;
    /// `cu_skip_flag`.
    pub(crate) const SKIP: u8 = 2;
    /// The loop filters leave its samples as they are: PCM with `pcm_loop_filter_disabled_flag`
    /// or `cu_transquant_bypass_flag`.
    pub(crate) const UNFILTERED: u8 = 4;
    /// Its luma transform block holds a non-zero coefficient.
    pub(crate) const CODED: u8 = 8;
    /// Its left side is an edge to filter, of a transform block or a prediction block.
    pub(crate) const LEFT: u8 = 1;
    /// Its top side is one.
    pub(crate) const TOP: u8 = 2;
    /// Its left side is a transform block's edge.
    pub(crate) const LEFT_TRANSFORM: u8 = 4;
    /// Its top side is one.
    pub(crate) const TOP_TRANSFORM: u8 = 8;

    /// `CtDepth`.
    #[inline]
    pub(crate) fn depth(self) -> u8 {
        self.flags >> 4 & 3
    }

    /// Whether every one of `flags` is set.
    #[inline]
    pub(crate) fn has(self, flags: u8) -> bool {
        self.flags & flags == flags
    }
}

/// A picture a slice's reference list names: its order count, its marking, and the slot of
/// the decoded picture buffer that tells one picture from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct RefEntry {
    pub(crate) poc: i32,
    pub(crate) long_term: bool,
    pub(crate) slot: u8,
}

/// What a slice leaves for the loop filters and for pictures that take its motion.
#[derive(Debug, Clone, Default)]
pub(crate) struct SliceInfo {
    /// Its reference lists.
    pub(crate) refs: [[RefEntry; 16]; 2],
    /// `slice_beta_offset_div2` and `slice_tc_offset_div2`.
    pub(crate) beta_offset: i32,
    pub(crate) tc_offset: i32,
    /// `slice_loop_filter_across_slices_enabled_flag`.
    pub(crate) filter_across: bool,
}

/// A coding tree block's sample adaptive offset parameters, for Y, Cb and Cr (7.4.9.3.2).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Sao {
    /// `SaoTypeIdx`: 0 none, 1 band offset, 2 edge offset.
    pub(crate) kind: [u8; 3],
    /// `sao_band_position`.
    pub(crate) band: [u8; 3],
    /// `SaoEoClass`.
    pub(crate) class: [u8; 3],
    /// `SaoOffsetVal[ 1..4 ]`.
    pub(crate) offsets: [[i16; 4]; 3],
}

/// No slice of the picture has decoded this coding tree block.
pub(crate) const NO_SLICE: u32 = u32::MAX;

/// The picture being decoded.
#[derive(Debug, Default)]
pub(crate) struct Current {
    pub(crate) planes: [Plane; 3],
    pub(crate) bit_depth: u32,
    /// A [`Cell`] and a [`Motion`] for each 4x4 luma block.
    pub(crate) cells: Grid<Cell>,
    pub(crate) motion: Grid<Motion>,
    /// For each coding tree block in raster order, which of `slices` decoded it.
    pub(crate) ctb_slice: Vec<u32>,
    pub(crate) slices: Vec<SliceInfo>,
    pub(crate) sao: Vec<Sao>,
}

impl Current {
    /// An empty picture of `layout`'s size at `bit_depth`, within `limits`.
    pub(crate) fn new(layout: &Layout, bit_depth: u32, limits: &Limits) -> Result<Self, Error> {
        let (w, h) = (layout.width, layout.height);
        let grey = 1u16 << (bit_depth - 1);
        let ctbs = layout.ctbs();
        limits.allocation(ctbs as u64 * size_of::<Sao>() as u64, 0)?;
        Ok(Self {
            planes: [
                Plane::new(w, h, grey, limits)?,
                Plane::new(w / 2, h / 2, grey, limits)?,
                Plane::new(w / 2, h / 2, grey, limits)?,
            ],
            bit_depth,
            cells: Grid::new(w.div_ceil(4), h.div_ceil(4), limits)?,
            motion: Grid::new(w.div_ceil(4), h.div_ceil(4), limits)?,
            ctb_slice: vec![NO_SLICE; ctbs],
            slices: Vec::new(),
            sao: vec![Sao::default(); ctbs],
        })
    }

    /// The [`Cell`] of the 4x4 block holding luma sample (`x`, `y`).
    #[inline]
    pub(crate) fn cell(&self, x: usize, y: usize) -> Cell {
        self.cells.get(x >> 2, y >> 2)
    }

    /// The [`Motion`] of the 4x4 block holding luma sample (`x`, `y`).
    #[inline]
    pub(crate) fn motion_at(&self, x: usize, y: usize) -> Motion {
        self.motion.get(x >> 2, y >> 2)
    }

    /// The slice that decoded coding tree block `rs`, if one did.
    #[inline]
    pub(crate) fn slice_of(&self, rs: usize) -> Option<&SliceInfo> {
        let i = self.ctb_slice.get(rs).copied().unwrap_or(NO_SLICE);
        self.slices.get(i as usize)
    }

    /// The finished picture: its samples, and its motion kept for every 16x16 block, which is
    /// all a later picture reads of it (8.5.3.2.8).
    pub(crate) fn finish(self, layout: &Layout, poc: i32, limits: &Limits) -> Picture {
        let (w, h) = (
            self.motion.width.div_ceil(4),
            self.motion.height.div_ceil(4),
        );
        let mut motion = Grid::new(w, h, limits).unwrap_or_default();
        for y in 0..h {
            for x in 0..w {
                if let Some(m) = motion.at(x, y) {
                    *m = self.motion.get(x * 4, y * 4);
                }
            }
        }
        Picture {
            planes: self.planes,
            bit_depth: self.bit_depth,
            poc,
            motion,
            ctb_slice: self.ctb_slice,
            slices: self.slices,
            ctb_log2: layout.ctb_log2,
            ctbs_wide: layout.ctbs_wide,
        }
    }
}

/// A decoded picture, kept for reference and output.
#[derive(Debug, Default)]
pub(crate) struct Picture {
    pub(crate) planes: [Plane; 3],
    pub(crate) bit_depth: u32,
    pub(crate) poc: i32,
    /// The [`Motion`] of each 16x16 luma block's top-left 4x4 block.
    motion: Grid<Motion>,
    ctb_slice: Vec<u32>,
    slices: Vec<SliceInfo>,
    ctb_log2: u32,
    ctbs_wide: usize,
}

impl Picture {
    /// A picture of `layout`'s size with every sample mid-grey and no motion, standing for a
    /// reference picture the stream doesn't hold (8.3.3.2).
    pub(crate) fn grey(layout: &Layout, bit_depth: u32, limits: &Limits) -> Result<Self, Error> {
        let poc = 0;
        Ok(Current::new(layout, bit_depth, limits)?.finish(layout, poc, limits))
    }

    /// The motion of the block covering luma sample (`x`, `y`) rounded down to a multiple of
    /// 16, with the reference lists of the slice that decoded it; None for an intra block or
    /// one no slice decoded.
    pub(crate) fn collocated(&self, x: usize, y: usize) -> Option<(Motion, &SliceInfo)> {
        let m = self.motion.get(x >> 4, y >> 4);
        if !m.uses(0) && !m.uses(1) {
            return None;
        }
        let rs = (y >> self.ctb_log2) * self.ctbs_wide + (x >> self.ctb_log2);
        let i = self.ctb_slice.get(rs).copied().unwrap_or(NO_SLICE);
        Some((m, self.slices.get(i as usize)?))
    }

    /// Whether its planes are `width` by `height` luma samples at `bit_depth`.
    pub(crate) fn fits(&self, width: usize, height: usize, bit_depth: u32) -> bool {
        let [luma, ..] = &self.planes;
        luma.width == width && luma.height == height && self.bit_depth == bit_depth
    }
}
