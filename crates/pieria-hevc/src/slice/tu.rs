//! Transform trees and units (ITU-T H.265, 7.3.8.8 and 7.3.8.10): each transform block
//! predicted, if its coding unit is intra, then given its residual; and the edges the
//! deblocking filter will take (8.7.2.2 and 8.7.2.3).

use super::SliceDecoder;
use super::cu::{Cu, Part};
use crate::cabac::ctx;
use crate::error::Corrupt;
use crate::picture::Cell;
use crate::tools::Tool;
use crate::transform::{Kind, Scale, add, add_flat, flat, inverse};

/// A node of a transform tree.
#[derive(Debug, Clone, Copy)]
struct Node {
    x: usize,
    y: usize,
    /// The node it was split from.
    base: [usize; 2],
    log2: u32,
    depth: u32,
    /// Its place among the four its parent was split into.
    index: usize,
    /// `cbf_cb` and `cbf_cr`: its parent's coming in, then its own.
    chroma: [bool; 2],
}

impl SliceDecoder<'_> {
    /// A coding unit's transform tree, if `coded` (`rqt_root_cbf`), and its end.
    pub(super) fn residual(&mut self, cu: &Cu, coded: bool) -> Result<(), Corrupt> {
        if coded {
            let root = Node {
                x: cu.x,
                y: cu.y,
                base: [cu.x, cu.y],
                log2: cu.log2,
                depth: 0,
                index: 0,
                chroma: [true; 2],
            };
            self.transform_tree(cu, root)?;
        }
        self.end_coding_unit(cu)
    }

    /// `transform_tree( )` (7.3.8.8).
    fn transform_tree(&mut self, cu: &Cu, mut node: Node) -> Result<(), Corrupt> {
        let intra_split = cu.intra && cu.part == Part::Quarters;
        let inter_depth = u32::from(self.sps.max_transform_hierarchy_depth_inter);
        let max_depth = if cu.intra {
            u32::from(self.sps.max_transform_hierarchy_depth_intra) + u32::from(intra_split)
        } else {
            inter_depth
        };
        let log2 = node.log2;
        let forced = intra_split && node.depth == 0;
        let split = if log2 <= self.p.max_tb_log2
            && log2 > self.p.min_tb_log2
            && node.depth < max_depth
            && !forced
        {
            self.cabac
                .decision(ctx::SPLIT_TRANSFORM + (5 - log2) as usize)
        } else {
            let inter_split =
                inter_depth == 0 && !cu.intra && cu.part != Part::Whole && node.depth == 0;
            log2 > self.p.max_tb_log2 || forced || inter_split
        };
        if log2 > 2 {
            for cbf in &mut node.chroma {
                *cbf = *cbf && self.cabac.decision(ctx::CBF_CHROMA + node.depth as usize);
            }
        }
        if !split {
            let luma = if cu.intra || node.depth != 0 || node.chroma != [false; 2] {
                let inc = usize::from(node.depth == 0);
                self.cabac.decision(ctx::CBF_LUMA + inc)
            } else {
                true
            };
            return self.transform_unit(cu, &node, luma);
        }
        if log2 <= 2 {
            return Err(Corrupt);
        }
        let half = 1usize << (log2 - 1);
        for (index, (dx, dy)) in [(0, 0), (half, 0), (0, half), (half, half)]
            .into_iter()
            .enumerate()
        {
            let child = Node {
                x: node.x + dx,
                y: node.y + dy,
                base: [node.x, node.y],
                log2: log2 - 1,
                depth: node.depth + 1,
                index,
                chroma: node.chroma,
            };
            self.transform_tree(cu, child)?;
        }
        Ok(())
    }

    /// `transform_unit( )` (7.3.8.10), with the prediction of an intra coding unit's blocks.
    fn transform_unit(&mut self, cu: &Cu, node: &Node, luma: bool) -> Result<(), Corrupt> {
        let (x, y, log2) = (node.x, node.y, node.log2);
        if node.depth > 0 && !cu.intra {
            self.tools.hit(Tool::InterTransformSplit);
        }
        self.unit_edges(cu, node, luma);
        if luma || node.chroma != [false; 2] {
            self.delta_qp()?;
        }
        if cu.intra {
            let mode = self.pic.cell(x, y).intra_mode;
            self.predict_intra(0, x, y, log2, mode);
        }
        if luma {
            let mode = self.pic.cell(x, y).intra_mode;
            self.transform_block(cu, 0, [x, y], log2, mode)?;
        }
        // A 4x4 luma block's chroma comes with the fourth of its parent, at the parent's place.
        let (cx, cy, clog2) = match (log2, node.index) {
            (2, 3) => (node.base[0] / 2, node.base[1] / 2, 2),
            (2, _) => return Ok(()),
            _ => (x / 2, y / 2, log2 - 1),
        };
        for (c, cbf) in [(1, node.chroma[0]), (2, node.chroma[1])] {
            if cu.intra {
                self.predict_intra(c, cx, cy, clog2, cu.chroma_mode);
            }
            if cbf {
                self.transform_block(cu, c, [cx, cy], clog2, cu.chroma_mode)?;
            }
        }
        Ok(())
    }

    /// Reads the residual of the block at (`x`, `y`) of component `c`, in that component's
    /// samples, and adds it to the prediction there. `mode` is the block's intra prediction
    /// mode, which picks the scan of small intra blocks (7.4.9.11).
    fn transform_block(
        &mut self,
        cu: &Cu,
        c: usize,
        [x, y]: [usize; 2],
        log2: u32,
        mode: u8,
    ) -> Result<(), Corrupt> {
        let scan_idx = match mode {
            _ if !cu.intra || log2 > 3 || (log2 == 3 && c > 0) => 0,
            6..=14 => 2,
            22..=30 => 1,
            _ => 0,
        };
        match scan_idx {
            1 => self.tools.hit(Tool::ScanHorizontal),
            2 => self.tools.hit(Tool::ScanVertical),
            _ => {}
        }
        let depth = self.p.bit_depth;
        // Transform skip of blocks larger than 4x4 would use the flat factor; none is.
        let factors = self.factors.map(|f| f.of(log2, c, cu.intra));
        let scale = (!cu.bypass).then(|| Scale::new(log2, self.scaling_qp(c), depth, factors));
        let Ok(coded) = self.residual_coding(scale, log2, c, scan_idx) else {
            self.scratch.coeffs.fill(0);
            return Err(Corrupt);
        };
        let n = 1usize << log2;
        let kind = if cu.bypass {
            Kind::Bypass
        } else if coded.skip {
            Kind::Skip
        } else if cu.intra && log2 == 2 && c == 0 {
            Kind::Dst
        } else {
            Kind::Dct
        };
        let s = &mut *self.scratch;
        if kind == Kind::Dct && coded.extent == [0, 0] {
            // The first coefficient alone gives a flat residual.
            let first = s.coeffs.first_mut().map_or(0, std::mem::take);
            if let Some(plane) = self.pic.planes.get_mut(c) {
                add_flat(plane, x, y, n, flat(first, depth), depth);
            }
            self.count_transform(kind, log2, c);
            return Ok(());
        }
        let (Some(coeffs), Some(residual)) =
            (s.coeffs.get_mut(..n * n), s.residual.get_mut(..n * n))
        else {
            return Err(Corrupt);
        };
        inverse(
            kind,
            coeffs,
            residual,
            &mut s.middle,
            log2,
            depth,
            coded.extent,
        );
        // Zeros again, for the next block.
        let held = coeffs.get_mut(..n * (coded.extent[1] + 1));
        held.unwrap_or_default().fill(0);
        if let Some(plane) = self.pic.planes.get_mut(c) {
            add(plane, x, y, n, residual, depth);
        }
        self.count_transform(kind, log2, c);
        Ok(())
    }

    fn count_transform(&mut self, kind: Kind, log2: u32, c: usize) {
        if self.factors.is_some() && kind != Kind::Bypass {
            self.tools.hit(Tool::ScalingList);
        }
        if c > 0 && self.p.chroma_offset != [0, 0] {
            self.tools.hit(Tool::ChromaQpOffset);
        }
        match (kind, log2) {
            (Kind::Dst, _) => self.tools.hit(Tool::Dst),
            (Kind::Dct, 2) => self.tools.hit(Tool::Dct4),
            (Kind::Dct, 3) => self.tools.hit(Tool::Dct8),
            (Kind::Dct, 4) => self.tools.hit(Tool::Dct16),
            (Kind::Dct, _) => self.tools.hit(Tool::Dct32),
            _ => {}
        }
    }

    /// Whether the deblocking filter crosses from the block at (`xn`, `yn`) into the coding
    /// tree block `ctb`: not into another slice or tile where the slice or the picture
    /// parameter set says not to (8.7.2.1).
    fn crosses(&mut self, ctb: usize, xn: usize, yn: usize) -> bool {
        let n = self.lay.ctb_at(xn, yn);
        if n == ctb {
            return true;
        }
        let other_slice = self.pic.ctb_slice.get(n) != Some(&self.slice_index);
        let other_tile = self.lay.tile_of(n) != self.lay.tile_of(ctb);
        let tiles_cross = self
            .pps
            .tiles
            .as_ref()
            .is_none_or(|t| t.loop_filter_across_tiles_enabled);
        let stays = (other_slice && !self.sh.slice_loop_filter_across_slices_enabled)
            || (other_tile && !tiles_cross);
        if stays {
            self.tools.hit(Tool::DeblockBoundaryOff);
        }
        !stays
    }

    /// Marks a coding unit's sides and its prediction blocks' as edges to deblock.
    pub(super) fn cu_edges(&mut self, cu: &Cu) {
        if self.sh.slice_deblocking_filter_disabled {
            return;
        }
        let (x4, y4, n) = (cu.x >> 2, cu.y >> 2, 1usize << (cu.log2 - 2));
        let ctb = self.lay.ctb_at(cu.x, cu.y);
        let cells = |d: &mut Self, x: usize, y: usize, w: usize, h: usize, e: u8| {
            d.pic.cells.each(x, y, w, h, |c| c.edges |= e);
        };
        if cu.x > 0 && self.crosses(ctb, cu.x - 1, cu.y) {
            cells(self, x4, y4, 1, n, Cell::LEFT | Cell::LEFT_TRANSFORM);
        }
        if cu.y > 0 && self.crosses(ctb, cu.x, cu.y - 1) {
            cells(self, x4, y4, n, 1, Cell::TOP | Cell::TOP_TRANSFORM);
        }
        let (half, quarter) = (n / 2, n / 4);
        match cu.part {
            Part::Whole => {}
            Part::Columns => cells(self, x4 + half, y4, 1, n, Cell::LEFT),
            Part::Rows => cells(self, x4, y4 + half, n, 1, Cell::TOP),
            Part::Quarters => {
                cells(self, x4 + half, y4, 1, n, Cell::LEFT);
                cells(self, x4, y4 + half, n, 1, Cell::TOP);
            }
            Part::Left => cells(self, x4 + quarter, y4, 1, n, Cell::LEFT),
            Part::Right => cells(self, x4 + n - quarter, y4, 1, n, Cell::LEFT),
            Part::Top => cells(self, x4, y4 + quarter, n, 1, Cell::TOP),
            Part::Bottom => cells(self, x4, y4 + n - quarter, n, 1, Cell::TOP),
        }
    }

    /// Marks a transform unit's sides inside its coding unit as edges, and its blocks as
    /// coded if its luma block holds coefficients.
    fn unit_edges(&mut self, cu: &Cu, node: &Node, luma: bool) {
        let (x4, y4, n) = (node.x >> 2, node.y >> 2, 1usize << (node.log2 - 2));
        if luma {
            self.pic
                .cells
                .each(x4, y4, n, n, |c| c.flags |= Cell::CODED);
        }
        if self.sh.slice_deblocking_filter_disabled {
            return;
        }
        if node.x > cu.x {
            let e = Cell::LEFT | Cell::LEFT_TRANSFORM;
            self.pic.cells.each(x4, y4, 1, n, |c| c.edges |= e);
        }
        if node.y > cu.y {
            let e = Cell::TOP | Cell::TOP_TRANSFORM;
            self.pic.cells.each(x4, y4, n, 1, |c| c.edges |= e);
        }
    }
}
