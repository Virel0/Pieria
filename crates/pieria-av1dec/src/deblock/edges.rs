//! Which edges the loop filter filters, and how: the edge loop filter process (7.14.2) up to
//! its filter.

use super::Strength;
use super::Strengths;
use super::lines::{Eight, Limits};
use crate::consts::{block_height, block_width, refs, subsampled_size, tx_height, tx_width};
use crate::frame::{FrameCtx, Mi};
use crate::plane::{Cell, Grid};
use crate::util::at;

/// Four places of an edge to filter: by filters of up to how many samples, and at which level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Edge {
    pub(super) len: usize,
    pub(super) level: usize,
}

/// The loop filter of one plane and one direction of its edges.
#[derive(Clone, Copy)]
pub(super) struct Edges<'a> {
    pub(super) f: &'a FrameCtx<'a>,
    pub(super) mi: &'a Grid<Mi>,
    pub(super) plane: usize,
    /// 0 for the vertical edges, 1 for the horizontal ones.
    pub(super) pass: usize,
    /// The levels of a block nobody decoded.
    pub(super) unread: [u8; 4],
    pub(super) strengths: &'a Strengths,
}

/// The blocks either side of the edges of a line of a plane's 4x4 blocks.
#[derive(Clone, Copy)]
pub(super) struct Line<'a> {
    pub(super) edges: Edges<'a>,
    /// The blocks, and those whose transform sizes are the plane's.
    pub(super) blocks: &'a [Cell],
    pub(super) sizes: &'a [Cell],
    /// The same before a horizontal edge.
    pub(super) blocks_before: &'a [Cell],
    pub(super) sizes_before: &'a [Cell],
    /// The line's first row of samples.
    pub(super) y: usize,
}

impl<'a> Edges<'a> {
    /// The line of the plane's blocks on row `row` of the frame's 4x4 blocks, unless none of
    /// its edges is filtered.
    pub(super) fn line(self, row: usize) -> Option<Line<'a>> {
        let (sub_x, sub_y) = self.f.sub(self.plane);
        let height = self.f.hdr.size.frame_height as usize;
        if row * 4 >= height || (self.pass == 1 && row == 0) {
            return None;
        }
        let y = (row * 4) >> sub_y;
        let row = row | sub_y;
        let up = if self.pass == 1 { 1 << sub_y } else { 0 };
        Some(Line {
            edges: self,
            blocks: self.mi.row(row).get(sub_x..)?,
            sizes: self.mi.row(row >> sub_y << sub_y),
            blocks_before: self.mi.row(row - up).get(sub_x..)?,
            sizes_before: self.mi.row((row - up) >> sub_y << sub_y),
            y,
        })
    }

    /// How many 4x4 blocks of the plane a line has.
    pub(super) fn cols(&self) -> usize {
        let (sub_x, _) = self.f.sub(self.plane);
        let width = self.f.hdr.size.frame_width as usize;
        self.f.mi_cols.min(width.div_ceil(4)).div_ceil(1 << sub_x)
    }

    /// The level `mi`'s edges are filtered at.
    #[inline(always)]
    pub(super) fn level(&self, mi: &Mi) -> usize {
        let levels = if mi.written { &mi.levels } else { &self.unread };
        let i = if self.plane == 0 {
            self.pass
        } else {
            self.plane + 1
        };
        usize::from(at(levels, i))
    }

    /// The limits of eight places, four at each of the two levels.
    #[inline(always)]
    pub(super) fn limits<V: Eight>(&self, has: V::Has, levels: [usize; 2]) -> Limits<V> {
        let up = self.f.bit_depth - 8;
        let [a, b] = levels.map(|level| at(self.strengths, level));
        let both = |of: fn(Strength) -> i32| {
            let [a, b] = [a, b].map(|s| (of(s) << up) as u16);
            V::load(has, &[a, a, a, a, b, b, b, b])
        };
        Limits {
            limit: both(|s| s.limit),
            blimit: both(|s| s.blimit),
            thresh: both(|s| s.thresh),
        }
    }
}

impl Line<'_> {
    /// The edge loop filter process (7.14.2) up to its filter, for the plane's 4x4 block
    /// `col` of the line: what the edge before it is filtered with, if it is, and how many
    /// blocks on the next one is that may be different. None past the line's end.
    #[inline(always)]
    pub(super) fn at(&self, col: usize) -> Option<(Option<Edge>, usize)> {
        let &Edges { f, plane, pass, .. } = &self.edges;
        let (sub_x, sub_y) = f.sub(plane);
        let (here, tx) = (
            self.edges.mi.kept().get(self.blocks.get(col << sub_x)?),
            self.sizes.get(col << sub_x)?,
        );
        let tx_size = usize::from(at(&tx.lf_tx, plane));
        // To the end of the transform block, all of which lies in one block.
        let left_in = |tx_size: usize| {
            let w4 = tx_width(tx_size) / 4;
            w4 - (col & (w4 - 1))
        };
        let step = left_in(tx_size);
        // Where the edge lies across its direction.
        let (place, tx_length) = if pass == 0 {
            (col * 4, tx_width(tx_size))
        } else {
            (self.y, tx_height(tx_size))
        };
        // Every length is a power of two, which spares dividing by it.
        let within = |length: usize| place & (length - 1) != 0;
        if within(tx_length) {
            return Some((None, step));
        }
        // Inside an inter block without a residual only the block's own edges count.
        if here.skip && here.ref_frame[0] > refs::INTRA {
            let plane_size = subsampled_size(usize::from(here.size), sub_x, sub_y);
            let length = if pass == 0 {
                block_width(plane_size)
            } else {
                block_height(plane_size)
            };
            if within(length) {
                return Some((None, step));
            }
        }
        let left = 1 - pass;
        let Some(col_before) = col.checked_sub(left) else {
            return Some((None, step));
        };
        let before = self.blocks_before.get(col_before << sub_x);
        let tx_before = self.sizes_before.get(col_before << sub_x);
        let (Some(before), Some(tx_before)) = (before, tx_before) else {
            return Some((None, step));
        };
        let tx_before = usize::from(at(&tx_before.lf_tx, plane));
        let (length, step) = if pass == 0 {
            (tx_length.min(tx_width(tx_before)), step)
        } else {
            (
                tx_length.min(tx_height(tx_before)),
                step.min(left_in(tx_before)),
            )
        };
        let mut level = self.edges.level(here);
        if level == 0 {
            level = self.edges.level(self.edges.mi.kept().get(before));
        }
        let len = match (length, plane) {
            (4, _) => 4,
            (_, 1..) => 6,
            (8, _) => 8,
            _ => 16,
        };
        Some(((level != 0).then_some(Edge { len, level }), step))
    }

    /// [`Line::at`], and in tests, whether the blocks to the next one say the same.
    #[inline(always)]
    pub(super) fn edge(&self, col: usize) -> Option<(Option<Edge>, usize)> {
        let found = self.at(col);
        #[cfg(test)]
        if let Some((edge, step)) = found {
            for next in col + 1..(col + step).min(self.edges.cols()) {
                let next = self.at(next).unwrap().0;
                assert_eq!(next, if self.edges.pass == 0 { None } else { edge });
            }
        }
        found
    }
}
