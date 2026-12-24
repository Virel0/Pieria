//! Coding units (ITU-T H.265, 7.3.8.5 to 7.3.8.7): prediction mode and partitioning, PCM
//! samples, and luma intra prediction modes with their derivation from the neighbours' (8.4.2).

use super::SliceDecoder;
use crate::cabac::{Cabac, ctx};
use crate::error::Corrupt;
use crate::picture::Cell;
use crate::plane::{Sample, lines_mut, of_either};
use crate::tools::Tool;

/// `PartMode` (table 7-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// `PART_2Nx2N`.
    Whole,
    /// `PART_2NxN`.
    Rows,
    /// `PART_Nx2N`.
    Columns,
    /// `PART_NxN`.
    Quarters,
    /// `PART_2NxnU`.
    Top,
    /// `PART_2NxnD`.
    Bottom,
    /// `PART_nLx2N`.
    Left,
    /// `PART_nRx2N`.
    Right,
}

impl Part {
    /// The prediction blocks of a coding block of `s` samples: each (x, y, width, height).
    pub(super) fn blocks(self, s: usize) -> ([[usize; 4]; 4], usize) {
        let (h, q) = (s / 2, s / 4);
        let z = [0; 4];
        match self {
            Self::Whole => ([[0, 0, s, s], z, z, z], 1),
            Self::Rows => ([[0, 0, s, h], [0, h, s, h], z, z], 2),
            Self::Columns => ([[0, 0, h, s], [h, 0, h, s], z, z], 2),
            Self::Quarters => ([[0, 0, h, h], [h, 0, h, h], [0, h, h, h], [h, h, h, h]], 4),
            Self::Top => ([[0, 0, s, q], [0, q, s, s - q], z, z], 2),
            Self::Bottom => ([[0, 0, s, s - q], [0, s - q, s, q], z, z], 2),
            Self::Left => ([[0, 0, q, s], [q, 0, s - q, s], z, z], 2),
            Self::Right => ([[0, 0, s - q, s], [s - q, 0, q, s], z, z], 2),
        }
    }
}

/// A coding unit, as its prediction and transform units read it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cu {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) log2: u32,
    pub(crate) intra: bool,
    /// `cu_transquant_bypass_flag`.
    pub(crate) bypass: bool,
    pub(crate) part: Part,
    /// `CtDepth`.
    pub(crate) depth: u8,
    /// The chroma intra prediction mode (8.4.3).
    pub(crate) chroma_mode: u8,
}

/// `part_mode` (9.3.3.7, table 9-45) of a coding unit `1 << log2` samples across, intra or
/// not, of the smallest size (`least`) or not, with asymmetric partitions allowed (`amp`) or not.
pub(crate) fn part_mode(
    cabac: &mut Cabac<'_>,
    intra: bool,
    least: bool,
    log2: u32,
    amp: bool,
) -> Part {
    if cabac.decision(ctx::PART_MODE) {
        return Part::Whole;
    }
    if intra {
        return Part::Quarters;
    }
    let rows = cabac.decision(ctx::PART_MODE + 1);
    if least {
        return match (rows, log2) {
            (true, _) => Part::Rows,
            (false, 3) => Part::Columns,
            _ if cabac.decision(ctx::PART_MODE + 2) => Part::Columns,
            _ => Part::Quarters,
        };
    }
    if !amp || cabac.decision(ctx::PART_MODE + 3) {
        return if rows { Part::Rows } else { Part::Columns };
    }
    match (rows, cabac.bypass()) {
        (true, false) => Part::Top,
        (true, true) => Part::Bottom,
        (false, false) => Part::Left,
        (false, true) => Part::Right,
    }
}

/// Bits read most significant first from bytes, for PCM samples.
struct Raw<'a> {
    data: &'a [u8],
    bit: usize,
}

impl Raw<'_> {
    fn read(&mut self, n: u32) -> u16 {
        let mut v = 0u16;
        for _ in 0..n {
            let byte = self.data.get(self.bit / 8).copied().unwrap_or(0);
            v = v << 1 | u16::from(byte >> (7 - self.bit % 8) & 1);
            self.bit += 1;
        }
        v
    }
}

impl SliceDecoder<'_> {
    /// `coding_unit( )` (7.3.8.5).
    pub(super) fn coding_unit(
        &mut self,
        x: usize,
        y: usize,
        log2: u32,
        depth: u8,
    ) -> Result<(), Corrupt> {
        let size = 1usize << log2;
        let bypass = self.pps.transquant_bypass_enabled && self.cabac.decision(ctx::BYPASS);
        let skip = !self.p.intra_slice && {
            let skipped = |xn: i32, yn: i32| {
                self.available(x, y, xn, yn)
                    && self.pic.cell(xn as usize, yn as usize).has(Cell::SKIP)
            };
            let inc = usize::from(skipped(x as i32 - 1, y as i32))
                + usize::from(skipped(x as i32, y as i32 - 1));
            self.cabac.decision(ctx::SKIP + inc)
        };
        self.update_qp();
        let mut cu = Cu {
            x,
            y,
            log2,
            intra: false,
            bypass,
            part: Part::Whole,
            depth,
            chroma_mode: 1,
        };
        let unfiltered = if bypass { Cell::UNFILTERED } else { 0 };
        if bypass {
            self.tools.hit(Tool::Bypass);
        }
        if skip {
            self.tools.hit(Tool::Skip);
            self.mark(&cu, Cell::SKIP | unfiltered);
            self.cu_edges(&cu);
            self.prediction_unit(&cu, [0, 0, size, size], 0, true)?;
            return self.end_coding_unit(&cu);
        }
        cu.intra = self.p.intra_slice || self.cabac.decision(ctx::PRED_MODE);
        if !cu.intra || log2 == self.p.min_cb_log2 {
            let (least, amp) = (self.p.min_cb_log2, self.sps.amp_enabled);
            cu.part = part_mode(&mut self.cabac, cu.intra, log2 == least, log2, amp);
        }
        self.mark(&cu, unfiltered | if cu.intra { Cell::INTRA } else { 0 });
        self.cu_edges(&cu);
        if cu.intra {
            if self.pcm_flag(&cu) {
                self.pcm_sample(&cu)?;
                return self.end_coding_unit(&cu);
            }
            cu.chroma_mode = self.intra_modes(&cu);
            return self.residual(&cu, true);
        }
        let (blocks, count) = cu.part.blocks(size);
        let mut merged = false;
        for (i, b) in blocks.iter().take(count).enumerate() {
            let merge = self.prediction_unit(&cu, *b, i, false)?;
            merged |= i == 0 && merge;
        }
        self.count_part(cu.part);
        let coded = (cu.part == Part::Whole && merged) || self.cabac.decision(ctx::RQT_ROOT_CBF);
        self.residual(&cu, coded)
    }

    fn count_part(&mut self, part: Part) {
        match part {
            Part::Whole => {}
            Part::Rows => self.tools.hit(Tool::Part2NxN),
            Part::Columns => self.tools.hit(Tool::PartNx2N),
            Part::Quarters => self.tools.hit(Tool::PartNxN),
            _ => self.tools.hit(Tool::Amp),
        }
    }

    /// Sets the coding unit's blocks' flags, with DC as the intra mode later blocks see until
    /// its own modes are known.
    fn mark(&mut self, cu: &Cu, flags: u8) {
        let n = 1usize << (cu.log2 - 2);
        let flags = flags | cu.depth << 4;
        self.pic.cells.each(cu.x >> 2, cu.y >> 2, n, n, |c| {
            c.flags = flags;
            c.intra_mode = 1;
        });
    }

    /// Ends a coding unit: its QP is its blocks', and the next quantization group's `qPY_PREV`.
    pub(super) fn end_coding_unit(&mut self, cu: &Cu) -> Result<(), Corrupt> {
        let n = 1usize << (cu.log2 - 2);
        let qp = self.qp_y as i8;
        self.pic
            .cells
            .each(cu.x >> 2, cu.y >> 2, n, n, |c| c.qp = qp);
        self.carried.last_qp = self.qp_y;
        Ok(())
    }

    /// `pcm_flag`, where a coding unit may send it.
    fn pcm_flag(&mut self, cu: &Cu) -> bool {
        let Some(pcm) = &self.sps.pcm else {
            return false;
        };
        let least = u32::from(pcm.log2_min_pcm_luma_coding_block_size_minus3) + 3;
        let most = least + u32::from(pcm.log2_diff_max_min_pcm_luma_coding_block_size);
        cu.part == Part::Whole && (least..=most).contains(&cu.log2) && self.cabac.terminate()
    }

    /// `pcm_sample( )` (7.3.8.7): the coding unit's samples as they are, after which the
    /// arithmetic decoder starts again.
    fn pcm_sample(&mut self, cu: &Cu) -> Result<(), Corrupt> {
        let Some(pcm) = self.sps.pcm else {
            return Err(Corrupt);
        };
        self.tools.hit(Tool::Pcm);
        let size = 1usize << cu.log2;
        let depths = [
            u32::from(pcm.pcm_sample_bit_depth_luma_minus1) + 1,
            u32::from(pcm.pcm_sample_bit_depth_chroma_minus1) + 1,
        ];
        let start = self.cabac.next_byte();
        let mut raw = Raw {
            data: self.cabac.data(),
            bit: start * 8,
        };
        let total = size * size * depths[0] as usize + size * size / 2 * depths[1] as usize;
        if start + total.div_ceil(8) > raw.data.len() {
            return Err(Corrupt);
        }
        for (c, plane) in self.pic.planes.iter_mut().enumerate() {
            let (sub, bits) = if c == 0 {
                (0, depths[0])
            } else {
                (1, depths[1])
            };
            let (px, py, n) = (cu.x >> sub, cu.y >> sub, size >> sub);
            let shift = self.p.bit_depth.saturating_sub(bits);
            let (at, stride) = (plane.at(px, py), plane.width);
            of_either!(&mut plane.samples, d => {
                for s in lines_mut(d, at, stride, n).take(n).flatten() {
                    *s = Sample::new(i32::from(raw.read(bits) << shift));
                }
            });
        }
        if pcm.pcm_loop_filter_disabled {
            let n = size >> 2;
            self.pic
                .cells
                .each(cu.x >> 2, cu.y >> 2, n, n, |c| c.flags |= Cell::UNFILTERED);
        }
        self.cabac.start(start + total.div_ceil(8));
        self.cabac.check_start()
    }

    /// Reads a coding unit's luma intra prediction modes and its chroma one, setting each
    /// prediction block's `IntraPredModeY` (8.4.2); gives the chroma mode (8.4.3).
    fn intra_modes(&mut self, cu: &Cu) -> u8 {
        let size = 1usize << cu.log2;
        let (blocks, count) = cu.part.blocks(size);
        if count == 4 {
            self.tools.hit(Tool::IntraNxN);
        }
        let mut prev = [false; 4];
        for p in prev.iter_mut().take(count) {
            *p = self.cabac.decision(ctx::PREV_INTRA);
        }
        let mut first = 1;
        for (i, (b, &prev)) in blocks.iter().zip(&prev).take(count).enumerate() {
            let coded = if prev {
                // mpm_idx: 0, 10 or 11.
                if !self.cabac.bypass() {
                    0
                } else {
                    1 + self.cabac.bypass_bits(1)
                }
            } else {
                self.cabac.bypass_bits(5)
            };
            let [bx, by, bw, _] = *b;
            let (x, y) = (cu.x + bx, cu.y + by);
            let mode = self.luma_mode(x, y, prev, coded as u8);
            let n = bw >> 2;
            self.pic
                .cells
                .each(x >> 2, y >> 2, n, n, |c| c.intra_mode = mode);
            if i == 0 {
                first = mode;
            }
        }
        // intra_chroma_pred_mode: 0 for 4, else 1 and two bits (table 9-46).
        let chroma = if self.cabac.decision(ctx::INTRA_CHROMA) {
            self.cabac.bypass_bits(2) as usize
        } else {
            4
        };
        match [0u8, 26, 10, 1].get(chroma) {
            Some(&mode) if mode == first => 34,
            Some(&mode) => mode,
            None => first,
        }
    }

    /// `IntraPredModeY` of the prediction block at (`x`, `y`) from its neighbours' and
    /// `mpm_idx` or `rem_intra_luma_pred_mode` (8.4.2).
    fn luma_mode(&self, x: usize, y: usize, prev: bool, coded: u8) -> u8 {
        let cand = |xn: i32, yn: i32, above: bool| {
            if !self.available(x, y, xn, yn) {
                return 1;
            }
            let cell = self.pic.cell(xn as usize, yn as usize);
            let outside = above && (yn as usize) < (y >> self.p.ctb_log2) << self.p.ctb_log2;
            if !cell.has(Cell::INTRA) || outside {
                1
            } else {
                cell.intra_mode
            }
        };
        let a = cand(x as i32 - 1, y as i32, false);
        let b = cand(x as i32, y as i32 - 1, true);
        let mut list = if a == b {
            if a < 2 {
                [0, 1, 26]
            } else {
                [a, 2 + ((a + 29) % 32), 2 + ((a - 2 + 1) % 32)]
            }
        } else {
            let third = if a != 0 && b != 0 {
                0
            } else if a != 1 && b != 1 {
                1
            } else {
                26
            };
            [a, b, third]
        };
        if prev {
            return list.get(usize::from(coded)).copied().unwrap_or(1);
        }
        list.sort_unstable();
        list.iter()
            .fold(coded, |mode, &c| mode + u8::from(mode >= c))
    }
}

#[cfg(test)]
mod tests;
