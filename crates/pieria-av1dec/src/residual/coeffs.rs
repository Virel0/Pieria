//! A transform block's coefficients (5.11.39) and the contexts they are read with (8.3.2).

use pieria_av1_tables as tables;

use super::TxBlock;
use super::tx_type::{scan, tx_class};
use crate::block::Block;
use crate::cdf;
use crate::consts::{
    block_height, block_width, subsampled_size, tx, tx_height, tx_height_log2, tx_width,
    tx_width_log2,
};
use crate::ec::{Hint, Symbols};
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, idx, put};

/// `NUM_BASE_LEVELS`, `COEFF_BASE_RANGE` and `BR_CDF_SIZE`.
const NUM_BASE_LEVELS: i32 = 2;
const COEFF_BASE_RANGE: i32 = 12;
const BR_CDF_SIZE: i32 = 4;
/// `SIG_COEF_CONTEXTS`.
const SIG_COEF_CONTEXTS: usize = 42;
/// The longest Golomb prefix read: longer ones only come from damaged data.
const MAX_GOLOMB_LENGTH: u32 = 32;

/// What the coefficients of one transform block are read under.
struct Shape {
    /// `txSzCtx` and `ptype`.
    size_ctx: usize,
    ptype: usize,
    /// The log2 of the width of the block as coded (`bwl`), and its coded width and height.
    bwl: usize,
    width: i32,
    height: i32,
    tx: usize,
    class: usize,
}

impl Shape {
    /// `|Quant|` at (`row`, `col`), 0 outside the block.
    fn level(&self, quant: &[i32], row: i32, col: i32) -> i32 {
        if row < 0 || col < 0 || row >= self.height || col >= self.width {
            return 0;
        }
        at(quant, ((row as usize) << self.bwl) + col as usize).abs()
    }

    /// `get_coeff_base_ctx( … )` for a coefficient before the last.
    fn base_ctx(&self, quant: &[i32], pos: usize) -> usize {
        let row = (pos >> self.bwl) as i32;
        let col = (pos - ((row as usize) << self.bwl)) as i32;
        let offsets = tables::SIG_REF_DIFF_OFFSET
            .get(self.class * 10..self.class * 10 + 10)
            .unwrap_or_default();
        let mut mag = 0;
        for pair in offsets.as_chunks::<2>().0 {
            let [dr, dc] = pair.map(i32::from);
            mag += self.level(quant, row + dr, col + dc).min(3);
        }
        let ctx = (((mag + 1) >> 1).min(4)) as usize;
        if self.class == 0 {
            if row == 0 && col == 0 {
                return 0;
            }
            let (r, c) = (row.min(4) as usize, col.min(4) as usize);
            return ctx + idx(&tables::COEFF_BASE_CTX_OFFSET, (self.tx * 5 + r) * 5 + c);
        }
        let along = if self.class == 2 { row } else { col };
        ctx + idx(&tables::COEFF_BASE_POS_CTX_OFFSET, along.min(2) as usize)
    }

    /// The context of `coeff_base_eob` for the last coefficient, at scan place `c`.
    fn eob_ctx(&self, c: usize) -> usize {
        let area = (self.height as usize) << self.bwl;
        if c == 0 {
            0
        } else if c <= area / 8 {
            1
        } else if c <= area / 4 {
            2
        } else {
            3
        }
    }

    /// The context of `coeff_br`.
    fn br_ctx(&self, quant: &[i32], pos: usize) -> usize {
        let row = (pos >> self.bwl) as i32;
        let col = (pos - ((row as usize) << self.bwl)) as i32;
        let offsets = tables::MAG_REF_OFFSET_WITH_TX_CLASS
            .get(self.class * 6..self.class * 6 + 6)
            .unwrap_or_default();
        let mut mag = 0;
        for pair in offsets.as_chunks::<2>().0 {
            let [dr, dc] = pair.map(i32::from);
            mag += self
                .level(quant, row + dr, col + dc)
                .min(COEFF_BASE_RANGE + NUM_BASE_LEVELS + 1);
        }
        let mag = (((mag + 1) >> 1).min(6)) as usize;
        let near = match self.class {
            0 => row < 2 && col < 2,
            1 => col == 0,
            _ => row == 0,
        };
        if pos == 0 {
            mag
        } else if near {
            mag + 7
        } else {
            mag + 14
        }
    }
}

/// Entries `from` to `to` of a plane's line of contexts.
fn part(lines: &[Vec<u8>; 3], plane: usize, from: usize, to: usize) -> &[u8] {
    let line = lines.get(plane).map_or(&[][..], |v| v);
    line.get(from..to.max(from)).unwrap_or_default()
}

/// One kind of context along the top and the left of a transform block.
struct Sides<'a> {
    above: &'a [u8],
    left: &'a [u8],
}

impl<S: Symbols> Tile<'_, S> {
    /// The contexts above and left of a transform block: the level contexts, then the DC
    /// contexts, of the 4x4 blocks along it that lie in the frame.
    fn neighbours(&self, block: &TxBlock) -> [Sides<'_>; 2] {
        let (sx, sy) = self.f.sub(block.plane);
        let (x4, y4) = (block.x >> 2, block.y >> 2);
        let (w4, h4) = (tx_width(block.tx) >> 2, tx_height(block.tx) >> 2);
        let (max_x4, max_y4) = (self.f.mi_cols >> sx, self.f.mi_rows >> sy);
        let part = |lines, from, to| part(lines, block.plane, from, to);
        let c = &self.ctx;
        let (x_end, y_end) = ((x4 + w4).min(max_x4), (y4 + h4).min(max_y4));
        [
            Sides {
                above: part(&c.above_level, x4, x_end),
                left: part(&c.left_level, y4, y_end),
            },
            Sides {
                above: part(&c.above_dc, x4, x_end),
                left: part(&c.left_dc, y4, y_end),
            },
        ]
    }

    /// The context of `all_zero` (8.3.2).
    fn all_zero_ctx(&self, b: &Block, block: &TxBlock) -> usize {
        let (sx, sy) = self.f.sub(block.plane);
        let size = subsampled_size(b.size, sx, sy);
        let (bw, bh) = (block_width(size), block_height(size));
        let (w, h) = (tx_width(block.tx), tx_height(block.tx));
        let [level, dc] = self.neighbours(block);
        if block.plane == 0 {
            let top = level.above.iter().copied().max().unwrap_or(0);
            let left = level.left.iter().copied().max().unwrap_or(0);
            return if bw == w && bh == h {
                0
            } else if top == 0 && left == 0 {
                1
            } else if top == 0 || left == 0 {
                2 + usize::from(top.max(left) > 3)
            } else if top.max(left) <= 3 {
                4
            } else if top.min(left) <= 3 {
                5
            } else {
                6
            };
        }
        let any = |a: &[u8], b: &[u8]| usize::from(a.iter().chain(b).any(|&v| v != 0));
        7 + any(level.above, dc.above)
            + any(level.left, dc.left)
            + if bw * bh > w * h { 3 } else { 0 }
    }

    /// The context of `dc_sign`.
    fn dc_sign_ctx(&self, block: &TxBlock) -> usize {
        let [_, dc] = self.neighbours(block);
        let sum: i32 = dc
            .above
            .iter()
            .chain(dc.left)
            .map(|&sign| match sign {
                1 => -1,
                2 => 1,
                _ => 0,
            })
            .sum();
        match sum {
            ..0 => 1,
            0 => 0,
            _ => 2,
        }
    }

    /// `eob`: the number of coefficients up to the last one that isn't zero.
    fn read_eob(&mut self, shape: &Shape, class: usize) -> usize {
        let multi = tx_width_log2(shape.tx).min(5) + tx_height_log2(shape.tx).min(5) - 4;
        let ctx = shape.ptype * 2 + usize::from(class != 0);
        let eob_pt = 1 + match multi {
            0 => self.read(cdf::EOB_PT_16, ctx),
            1 => self.read(cdf::EOB_PT_32, ctx),
            2 => self.read(cdf::EOB_PT_64, ctx),
            3 => self.read(cdf::EOB_PT_128, ctx),
            4 => self.read(cdf::EOB_PT_256, ctx),
            5 => self.read(cdf::EOB_PT_512, shape.ptype),
            _ => self.read(cdf::EOB_PT_1024, shape.ptype),
        };
        let mut eob = if eob_pt < 2 {
            eob_pt
        } else {
            (1 << (eob_pt - 2)) + 1
        };
        if eob_pt >= 3 {
            let index = (shape.size_ctx * 2 + shape.ptype) * 9 + eob_pt - 3;
            if self.read(cdf::EOB_EXTRA, index) == 1 {
                eob += 1 << (eob_pt - 3);
            }
            for i in 1..eob_pt - 2 {
                if self.sym.literal(1) == 1 {
                    eob += 1 << (eob_pt - 3 - i);
                }
            }
        }
        eob
    }

    /// The levels of the coefficients, from the last to the first in scan order, before
    /// their signs.
    fn read_levels(&mut self, shape: &Shape, scan: &[u16], eob: usize) {
        let plane_ctx = shape.size_ctx * 2 + shape.ptype;
        let br_ctx = shape.size_ctx.min(tx::T32X32) * 2 + shape.ptype;
        for c in (0..eob).rev() {
            let pos = idx(scan, c);
            let mut level = if c == eob - 1 {
                1 + self.read(cdf::COEFF_BASE_EOB, plane_ctx * 4 + shape.eob_ctx(c)) as i32
            } else {
                let ctx = shape.base_ctx(&self.quant, pos);
                debug_assert!(ctx < SIG_COEF_CONTEXTS);
                self.read(cdf::COEFF_BASE, plane_ctx * 42 + ctx) as i32
            };
            if level > NUM_BASE_LEVELS {
                let ctx = shape.br_ctx(&self.quant, pos);
                for _ in 0..COEFF_BASE_RANGE / (BR_CDF_SIZE - 1) {
                    let more = self.read(cdf::COEFF_BR, br_ctx * 21 + ctx) as i32;
                    level += more;
                    if more < BR_CDF_SIZE - 1 {
                        break;
                    }
                }
            }
            put(&mut self.quant, pos, level);
        }
    }

    /// The signs and Golomb suffixes of the coefficients, in scan order. Gives `culLevel` and
    /// `dcCategory`.
    fn read_signs(&mut self, shape: &Shape, block: &TxBlock, scan: &[u16], eob: usize) -> (u8, u8) {
        let mut cul_level = 0u32;
        let mut dc_category = 0;
        for c in 0..eob {
            let pos = idx(scan, c);
            let mut level = at(&self.quant, pos);
            let sign = if level == 0 {
                false
            } else if c == 0 {
                let ctx = self.dc_sign_ctx(block);
                self.read(cdf::DC_SIGN, shape.ptype * 3 + ctx) == 1
            } else {
                self.sym.literal(1) == 1
            };
            if level > NUM_BASE_LEVELS + COEFF_BASE_RANGE {
                self.to.tools.hit(Tool::Golomb);
                let mut length = 1;
                while self.sym.literal(1) == 0 && length < MAX_GOLOMB_LENGTH {
                    length += 1;
                }
                let x = (0..length - 1).fold(1u32, |x, _| (x << 1) | self.sym.literal(1));
                level = (x as i32).wrapping_add(COEFF_BASE_RANGE + NUM_BASE_LEVELS);
            }
            if pos == 0 && level > 0 {
                dc_category = if sign { 1 } else { 2 };
            }
            level &= 0xFFFFF;
            cul_level = cul_level.saturating_add(level as u32);
            put(&mut self.quant, pos, if sign { -level } else { level });
        }
        (cul_level.min(63) as u8, dc_category)
    }

    /// `coeffs( plane, startX, startY, txSz )`: reads the block's coefficients into `Quant`
    /// and gives `eob`.
    pub(crate) fn coeffs(&mut self, b: &mut Block, block: &TxBlock) -> usize {
        let tx = block.tx;
        let sqr = idx(&tables::TX_SIZE_SQR, tx);
        let sqr_up = idx(&tables::TX_SIZE_SQR_UP, tx);
        let size_ctx = (sqr + sqr_up + 1) >> 1;
        let ptype = usize::from(block.plane > 0);
        self.sym.hint(Hint::Residual);
        let all_zero_ctx = self.all_zero_ctx(b, block);
        let all_zero = self.read(cdf::TXB_SKIP, size_ctx * 13 + all_zero_ctx) == 1;
        let (mut eob, mut cul_level, mut dc_category) = (0, 0, 0);
        if all_zero {
            if block.plane == 0 {
                self.keep_tx_type(block, 0);
            }
        } else {
            if block.plane == 0 {
                self.transform_type(b, block);
            }
            b.plane_tx_type = self.compute_tx_type(b, block);
            let adjusted = idx(&tables::ADJUSTED_TX_SIZE, tx);
            let shape = Shape {
                size_ctx,
                ptype,
                bwl: tx_width_log2(adjusted),
                width: tx_width(adjusted) as i32,
                height: tx_height(adjusted) as i32,
                tx,
                class: tx_class(b.plane_tx_type),
            };
            let scan = scan(tx, b.plane_tx_type);
            self.quant.fill(0);
            eob = self.read_eob(&shape, shape.class).min(scan.len());
            self.read_levels(&shape, scan, eob);
            (cul_level, dc_category) = self.read_signs(&shape, block, scan, eob);
        }
        self.sym.hint(Hint::Modes);
        let (x4, y4) = (block.x >> 2, block.y >> 2);
        let (w4, h4) = (tx_width(tx) >> 2, tx_height(tx) >> 2);
        let c = &mut self.ctx;
        let lines = [
            (c.above_level.get_mut(block.plane), x4..x4 + w4, cul_level),
            (c.above_dc.get_mut(block.plane), x4..x4 + w4, dc_category),
            (c.left_level.get_mut(block.plane), y4..y4 + h4, cul_level),
            (c.left_dc.get_mut(block.plane), y4..y4 + h4, dc_category),
        ];
        for (line, range, value) in lines {
            if let Some(part) = line.and_then(|l| l.get_mut(range)) {
                part.fill(value);
            }
        }
        eob
    }
}
