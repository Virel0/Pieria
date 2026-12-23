//! Coding tree units (ITU-T H.265, 7.3.8.2 to 7.3.8.4): sample adaptive offset parameters and
//! the coding quadtree.

use super::SliceDecoder;
use crate::cabac::ctx;
use crate::error::Corrupt;
use crate::picture::Sao;
use crate::tools::Tool;

impl SliceDecoder<'_> {
    /// `coding_tree_unit( )` at luma sample (`x`, `y`), raster address `rs`.
    pub(super) fn coding_tree_unit(
        &mut self,
        x: usize,
        y: usize,
        rs: usize,
    ) -> Result<(), Corrupt> {
        if self.sh.slice_sao_luma || self.sh.slice_sao_chroma {
            let sao = self.sao(rs);
            if let Some(entry) = self.pic.sao.get_mut(rs) {
                *entry = sao;
            }
        }
        self.coding_quadtree(x, y, self.p.ctb_log2, 0)
    }

    /// `sao( )` (7.3.8.3) for the coding tree block at raster address `rs`.
    fn sao(&mut self, rs: usize) -> Sao {
        let wide = self.lay.ctbs_wide;
        let same = |d: &Self, other: usize| {
            d.pic.ctb_slice.get(other) == Some(&d.slice_index)
                && d.lay.tile_of(other) == d.lay.tile_of(rs)
        };
        if !rs.is_multiple_of(wide) && same(self, rs - 1) && self.cabac.decision(ctx::SAO_MERGE) {
            self.tools.hit(Tool::SaoMerge);
            return self.pic.sao.get(rs - 1).copied().unwrap_or_default();
        }
        if rs >= wide && same(self, rs - wide) && self.cabac.decision(ctx::SAO_MERGE) {
            self.tools.hit(Tool::SaoMerge);
            return self.pic.sao.get(rs - wide).copied().unwrap_or_default();
        }
        let mut sao = Sao::default();
        // The offsets are scaled to the bit depth: by 1 at 8 and 10 bits.
        let most = (1u32 << (self.p.bit_depth.min(10) - 5)) - 1;
        let (mut chroma_kind, mut chroma_class) = (0, 0);
        for c in 0..3 {
            let on = if c == 0 {
                self.sh.slice_sao_luma
            } else {
                self.sh.slice_sao_chroma
            };
            if !on {
                continue;
            }
            // Cr has Cb's type and class.
            let kind = match c {
                2 => chroma_kind,
                _ if !self.cabac.decision(ctx::SAO_TYPE) => 0,
                _ => 1 + u8::from(self.cabac.bypass()),
            };
            chroma_kind = kind;
            if kind == 0 {
                continue;
            }
            let (offsets, band, class) =
                self.sao_offsets(kind, most, (c == 2).then_some(chroma_class));
            chroma_class = class;
            let entries = (
                sao.kind.get_mut(c),
                sao.band.get_mut(c),
                sao.class.get_mut(c),
                sao.offsets.get_mut(c),
            );
            if let (Some(k), Some(b), Some(cl), Some(o)) = entries {
                (*k, *b, *cl, *o) = (kind, band, class, offsets);
            }
        }
        sao
    }

    /// One component's offsets, with its band position for a band offset (`kind` 1) or its
    /// class for an edge offset, which Cr takes from Cb (`class`).
    fn sao_offsets(&mut self, kind: u8, most: u32, class: Option<u8>) -> ([i16; 4], u8, u8) {
        let mut offsets = [0i16; 4];
        for o in &mut offsets {
            let mut v = 0;
            while v < most && self.cabac.bypass() {
                v += 1;
            }
            *o = v as i16;
        }
        if kind == 1 {
            self.tools.hit(Tool::SaoBand);
            for o in &mut offsets {
                if *o != 0 && self.cabac.bypass() {
                    *o = -*o;
                }
            }
            return (offsets, self.cabac.bypass_bits(5) as u8, 0);
        }
        self.tools.hit(Tool::SaoEdge);
        let [a, b, c, d] = offsets;
        let class = class.unwrap_or_else(|| self.cabac.bypass_bits(2) as u8);
        ([a, b, -c, -d], 0, class)
    }

    /// `coding_quadtree( )` (7.3.8.4).
    fn coding_quadtree(&mut self, x: usize, y: usize, log2: u32, depth: u8) -> Result<(), Corrupt> {
        let size = 1usize << log2;
        let (wide, high) = (self.lay.width, self.lay.height);
        let split = if x + size <= wide && y + size <= high && log2 > self.p.min_cb_log2 {
            let inc = self.depth_above(x, y, depth);
            self.cabac.decision(ctx::SPLIT_CU + inc)
        } else {
            log2 > self.p.min_cb_log2
        };
        if self.pps.cu_qp_delta_enabled && log2 >= self.p.qg_log2 {
            self.delta_coded = false;
            self.cu_qp_delta = 0;
        }
        if log2 >= self.p.qg_log2 {
            self.start_quantization_group(x, y);
        }
        if !split {
            return self.coding_unit(x, y, log2, depth);
        }
        let half = size / 2;
        for (dx, dy) in [(0, 0), (half, 0), (0, half), (half, half)] {
            if x + dx < wide && y + dy < high {
                self.coding_quadtree(x + dx, y + dy, log2 - 1, depth + 1)?;
            }
        }
        Ok(())
    }

    /// `split_cu_flag`'s context (9.3.4.2.2): how many of the blocks to the left and above
    /// are split deeper than `depth`.
    fn depth_above(&self, x: usize, y: usize, depth: u8) -> usize {
        let deeper = |xn: i32, yn: i32| {
            self.available(x, y, xn, yn) && self.pic.cell(xn as usize, yn as usize).depth() > depth
        };
        usize::from(deeper(x as i32 - 1, y as i32)) + usize::from(deeper(x as i32, y as i32 - 1))
    }
}
