//! Pictures: the one being decoded ([`Current`]), with what its blocks leave for their
//! neighbours and for the loop filters, and a finished one kept for reference and output
//! ([`Picture`]).
//!
//! A picture is decoded into planes that hold only the lines still worked on; its lines are
//! copied to the finished picture's planes as the loop filters are done with them
//! ([`crate::rows`]). A finished picture is never written again, and is shared by reference
//! count with the pictures that predict from it; its planes go back to a pool when the last
//! of them lets it go, so a stream doesn't allocate a picture's worth of memory for every
//! picture.

use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits};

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

/// The planes and motion of pictures no longer needed, for later pictures to take.
pub(crate) type Pool = Arc<Mutex<Vec<([Plane; 3], Grid<Motion>)>>>;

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
    /// The finished picture's planes, filled from the top.
    pub(crate) out: [Plane; 3],
    /// The finished picture's motion.
    kept: Grid<Motion>,
    /// The value samples have before they are decoded, if it can be seen: where no picture
    /// is there to conceal lost blocks from.
    grey: Option<u16>,
}

impl Current {
    /// An empty picture of `layout`'s size at `bit_depth`, within `limits`, holding every line.
    #[cfg(test)]
    pub(crate) fn new(layout: &Layout, bit_depth: u32, limits: &Limits) -> Result<Self, Error> {
        let mut pic = Self::default();
        pic.begin(layout, bit_depth, limits, true, &Pool::default())?;
        pic.cover(layout.height);
        Ok(pic)
    }

    /// Makes this an empty picture of `layout`'s size at `bit_depth`, within `limits`, in the
    /// room the last picture leaves and in buffers from `pool`; with `grey`, samples are
    /// mid-grey until they are decoded.
    pub(crate) fn begin(
        &mut self,
        layout: &Layout,
        bit_depth: u32,
        limits: &Limits,
        grey: bool,
        pool: &Pool,
    ) -> Result<(), Error> {
        let (w, h) = (layout.width, layout.height);
        let ctbs = layout.ctbs();
        limits.allocation(ctbs as u64 * size_of::<Sao>() as u64, 0)?;
        self.bit_depth = bit_depth;
        self.grey = grey.then_some(1 << (bit_depth - 1));
        let sizes = [(w, h), (w / 2, h / 2), (w / 2, h / 2)];
        for (plane, (w, h)) in self.planes.iter_mut().zip(sizes) {
            plane.reset(w, h, bit_depth, limits)?;
        }
        let (wide4, high4) = (w.div_ceil(4), h.div_ceil(4));
        self.cells.reset(wide4, high4, limits)?;
        self.cells.clear();
        self.motion.reset(wide4, high4, limits)?;
        // A block never decoded has no motion, whatever picture the grid held before.
        self.motion.clear();
        (self.out, self.kept) = spare(pool, w, h, bit_depth).unwrap_or_default();
        for (plane, (w, h)) in self.out.iter_mut().zip(sizes) {
            plane.reset(w, h, bit_depth, limits)?;
            plane.hold_all();
        }
        self.kept
            .reset(wide4.div_ceil(4), high4.div_ceil(4), limits)?;
        for (line, (w, _)) in self.above.iter_mut().zip(sizes) {
            line.make(w, bit_depth);
        }
        self.ctb_slice.clear();
        self.ctb_slice.resize(ctbs, NO_SLICE);
        self.slices.clear();
        self.sao.clear();
        self.sao.resize(ctbs, Sao::default());
        self.rows.reset(layout);
        Ok(())
    }

    /// Makes the planes hold their lines down to luma line `end`.
    #[inline]
    pub(crate) fn cover(&mut self, end: usize) {
        let [luma, cb, cr] = &mut self.planes;
        luma.cover(end, self.grey);
        cb.cover(end / 2, self.grey);
        cr.cover(end / 2, self.grey);
    }

    /// Keeps line `y` of each plane's `ys` as it is before the deblocking filter changes it.
    pub(crate) fn keep_line(&mut self, ys: [usize; 3]) {
        for ((line, plane), y) in self.above.iter_mut().zip(&self.planes).zip(ys) {
            line.copy(0, &plane.samples, plane.at(0, y), plane.width);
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

    /// The finished picture, all its lines filtered: its samples, and its motion kept for
    /// every 16x16 block, which is all a later picture reads of it (8.5.3.2.8). Its buffers go
    /// to `pool` once nothing needs it. What the picture was decoded in stays for the next.
    pub(crate) fn finish(&mut self, layout: &Layout, poc: i32, pool: &Pool) -> Picture {
        let mut motion = std::mem::take(&mut self.kept);
        for y in 0..motion.height {
            let from = self.motion.row(y * 4).iter().step_by(4);
            for (to, m) in motion.row_mut(y).iter_mut().zip(from) {
                *to = *m;
            }
        }
        Picture {
            planes: std::mem::take(&mut self.out),
            bit_depth: self.bit_depth,
            poc,
            motion,
            ctb_slice: std::mem::take(&mut self.ctb_slice),
            slices: std::mem::take(&mut self.slices),
            ctb_log2: layout.ctb_log2,
            ctbs_wide: layout.ctbs_wide,
            pool: Some(Arc::clone(pool)),
        }
    }
}

/// Buffers from `pool` for a picture of `w` by `h` luma samples at `bit_depth`; those of other
/// pictures it holds are dropped.
fn spare(pool: &Pool, w: usize, h: usize, bit_depth: u32) -> Option<([Plane; 3], Grid<Motion>)> {
    let mut pool = pool.lock().unwrap_or_else(PoisonError::into_inner);
    while let Some(spare) = pool.pop() {
        let ([luma, ..], _) = &spare;
        if luma.is_of(w, h, bit_depth) {
            return Some(spare);
        }
    }
    None
}

/// A decoded picture, kept for reference and output.
#[derive(Debug)]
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
    /// Where its buffers go once it isn't needed.
    pool: Option<Pool>,
}

impl Picture {
    /// A picture of `layout`'s size with every sample mid-grey and no motion, standing for a
    /// reference picture the stream doesn't hold (8.3.3.2).
    pub(crate) fn grey(layout: &Layout, bit_depth: u32, limits: &Limits) -> Result<Self, Error> {
        let (w, h) = (layout.width, layout.height);
        let mut planes: [Plane; 3] = Default::default();
        let sizes = [(w, h), (w / 2, h / 2), (w / 2, h / 2)];
        for (plane, (w, h)) in planes.iter_mut().zip(sizes) {
            plane.reset(w, h, bit_depth, limits)?;
            plane.cover(h, Some(1 << (bit_depth - 1)));
        }
        Ok(Self {
            planes,
            bit_depth,
            poc: 0,
            motion: Grid::default(),
            ctb_slice: Vec::new(),
            slices: Vec::new(),
            ctb_log2: layout.ctb_log2,
            ctbs_wide: layout.ctbs_wide,
            pool: None,
        })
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
        luma.is_of(width, height, bit_depth) && self.bit_depth == bit_depth
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take() {
            let planes = std::mem::take(&mut self.planes);
            let motion = std::mem::take(&mut self.motion);
            let mut pool = pool.lock().unwrap_or_else(PoisonError::into_inner);
            pool.push((planes, motion));
        }
    }
}

#[cfg(test)]
mod tests {
    use pieria_headers::hevc::{parse_picture, parse_sequence};

    use super::*;
    use crate::craft::{Config, parameter_sets};

    #[test]
    fn a_picture_starts_with_no_motion_from_the_one_before() {
        let (limits, pool) = (Limits::default(), Pool::default());
        let sets = parameter_sets(&Config {
            size: [64, 64],
            ..Config::default()
        });
        let sps = parse_sequence(&sets[1], &limits).unwrap();
        let pps = parse_picture(&sets[2], &sps).unwrap();
        let layout = Layout::new(&sps, &pps, &limits).unwrap();
        let mut pic = Current::default();
        let begin = |pic: &mut Current| pic.begin(&layout, 8, &limits, false, &pool);
        begin(&mut pic).unwrap();
        let moved = Motion {
            mv: [[5, -7]; 2],
            ref_idx: [0, 1],
        };
        pic.motion.each(0, 0, 16, 16, |m| *m = moved);
        let before = pic.finish(&layout, 0, &pool);
        assert_eq!(before.motion.get(1, 2), moved);
        // Its buffers go back to the pool, and the next picture takes them.
        drop(before);
        begin(&mut pic).unwrap();
        assert_eq!(pic.motion_at(20, 40), Motion::default());
        let after = pic.finish(&layout, 1, &pool);
        assert_eq!(after.motion.get(1, 2), Motion::default());
    }
}
