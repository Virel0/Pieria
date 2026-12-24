//! The picture being decoded ([`Current`]), with what its blocks leave for their neighbours and
//! for the loop filters. It is decoded into planes that hold only the lines still worked on;
//! as the loop filters are done with lines, they go to the picture others read
//! ([`Picture`], [`crate::rows`]).

use std::sync::Arc;

use pieria_core::{Error, Limits};

use crate::finished::Picture;
use crate::grid::Grid;
use crate::layout::Layout;
use crate::plane::{Plane, Samples};
use crate::rows::Rows;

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
    /// The samples being decoded and filtered: only the lines still needed.
    pub(crate) planes: [Plane; 3],
    pub(crate) bit_depth: u32,
    /// A [`Cell`] and a [`Motion`] for each 4x4 luma block. A block that is intra, or not
    /// decoded, has no motion, unless a damaged segment left some there in this picture.
    pub(crate) cells: Grid<Cell>,
    pub(crate) motion: Grid<Motion>,
    /// For each coding tree block in raster order, which of `slices` decoded it.
    pub(crate) ctb_slice: Vec<u32>,
    pub(crate) slices: Vec<SliceInfo>,
    pub(crate) sao: Vec<Sao>,
    /// How far its rows of coding tree blocks have got.
    pub(crate) rows: Rows,
    /// The last line of each plane in the last row of coding tree blocks deblocked, as it was
    /// before: what intra prediction reads in the row below.
    above: [Samples; 3],
    /// The picture others read, filled in as this one's rows are finished.
    pub(crate) out: Option<Arc<Picture>>,
    /// The value samples have before they are decoded, if it can be seen: where no picture
    /// is there to conceal lost blocks from.
    grey: Option<u16>,
}

impl Current {
    /// An empty picture of `layout`'s size at `bit_depth`, within `limits`, holding every line.
    #[cfg(test)]
    pub(crate) fn new(layout: &Layout, bit_depth: u32, limits: &Limits) -> Result<Self, Error> {
        let pool = crate::finished::Pool::default();
        let out = Arc::new(Picture::new(layout, bit_depth, 0, limits, &pool)?);
        let mut pic = Self::default();
        pic.begin(layout, out, limits, true)?;
        pic.cover(layout.height);
        Ok(pic)
    }

    /// Whether a picture of `layout`'s size at `bit_depth` is within `limits`: what
    /// [`Current::begin`] would refuse.
    pub(crate) fn check(layout: &Layout, bit_depth: u32, limits: &Limits) -> Result<(), Error> {
        let samples = (layout.width as u64).saturating_mul(layout.height as u64);
        let each = if bit_depth > 8 { 2 } else { 1 };
        limits.allocation(layout.ctbs() as u64 * size_of::<Sao>() as u64, 0)?;
        limits.allocation(samples.saturating_mul(each), 0)?;
        let blocks = layout.width.div_ceil(4) as u64 * layout.height.div_ceil(4) as u64;
        limits.elements(blocks, 0)?;
        let each = size_of::<Cell>().max(size_of::<Motion>());
        limits.allocation(blocks.saturating_mul(each as u64), 0)?;
        Ok(())
    }

    /// Makes this an empty picture of `layout`'s size, within `limits`, in the room the last
    /// picture leaves, whose finished lines go to `out`; with `grey`, samples are mid-grey until
    /// they are decoded.
    pub(crate) fn begin(
        &mut self,
        layout: &Layout,
        out: Arc<Picture>,
        limits: &Limits,
        grey: bool,
    ) -> Result<(), Error> {
        let bit_depth = out.bit_depth;
        Self::check(layout, bit_depth, limits)?;
        let (w, h) = (layout.width, layout.height);
        let ctbs = layout.ctbs();
        self.bit_depth = bit_depth;
        self.grey = grey.then_some(1 << (bit_depth - 1));
        let sizes = [(w, h), (w / 2, h / 2), (w / 2, h / 2)];
        for (plane, (w, h)) in self.planes.iter_mut().zip(sizes) {
            plane.reset(w, h, bit_depth, limits)?;
        }
        let (wide4, high4) = (w.div_ceil(4), h.div_ceil(4));
        self.cells.reset(wide4, high4, limits)?;
        self.motion.reset(wide4, high4, limits)?;
        for (line, (w, _)) in self.above.iter_mut().zip(sizes) {
            line.make(w, bit_depth);
        }
        self.ctb_slice.clear();
        self.ctb_slice.resize(ctbs, NO_SLICE);
        self.slices.clear();
        self.sao.clear();
        self.sao.resize(ctbs, Sao::default());
        self.rows.reset(layout);
        self.out = Some(out);
        Ok(())
    }

    /// Makes the planes and grids hold their lines down to luma line `end`.
    #[inline]
    pub(crate) fn cover(&mut self, end: usize) {
        let [luma, cb, cr] = &mut self.planes;
        luma.cover(end, self.grey);
        cb.cover(end / 2, self.grey);
        cr.cover(end / 2, self.grey);
        self.cells.cover(end.div_ceil(4));
        self.motion.cover(end.div_ceil(4));
    }

    /// Keeps line `y` of each plane's `ys` as it is before the deblocking filter changes it.
    pub(crate) fn keep_line(&mut self, ys: [usize; 3]) {
        for ((line, plane), y) in self.above.iter_mut().zip(&self.planes).zip(ys) {
            line.copy(0, plane.samples.part(), plane.at(0, y), plane.width);
        }
    }

    /// The samples of component `c`'s line `y` before the deblocking filter, and where the
    /// line starts among them; its coding tree blocks are
    /// `1 << ctb_log2` of its samples across.
    #[inline]
    pub(crate) fn undeblocked(&self, c: usize, y: usize, ctb_log2: u32) -> (&Samples, usize) {
        let [luma, cb, cr] = &self.planes;
        let [above, above_cb, above_cr] = &self.above;
        let (plane, above) = match c {
            0 => (luma, above),
            1 => (cb, above_cb),
            _ => (cr, above_cr),
        };
        if y >> ctb_log2 < self.rows.deblocked {
            (above, 0)
        } else {
            (&plane.samples, plane.at(0, y))
        }
    }

    /// The [`Cell`] of the 4x4 block holding luma sample (`x`, `y`).
    #[inline]
    pub(crate) fn cell(&self, x: usize, y: usize) -> Cell {
        self.cells.get(x >> 2, y >> 2)
    }

    /// The [`Motion`] of the 4x4 block holding luma sample (`x`, `y`), which isn't intra.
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

    /// Hands the motion of the 16x16 blocks above luma line `end`, and which slices decoded
    /// the coding tree blocks above row `row`, to the picture others read.
    pub(crate) fn hand_on_motion(&self, end: usize, row: usize, layout: &Layout) {
        let Some(out) = &self.out else {
            return;
        };
        let wide = layout.width.div_ceil(16);
        out.motion.fill(end.div_ceil(16) * wide, |from, room| {
            for (y, to) in (from / wide..).zip(room.chunks_mut(wide)) {
                for (to, m) in to.iter_mut().zip(self.motion.row(y * 4).iter().step_by(4)) {
                    *to = *m;
                }
            }
        });
        out.ctb_slice.fill(row * layout.ctbs_wide, |from, room| {
            for (to, &slice) in room.iter_mut().zip(self.ctb_slice.iter().skip(from)) {
                *to = slice;
            }
        });
    }
}
