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
use crate::transform::COEF_SIDE;
use crate::util::{at, idx, put};

/// `NUM_BASE_LEVELS`, `COEFF_BASE_RANGE` and `BR_CDF_SIZE`.
const NUM_BASE_LEVELS: u32 = 2;
const COEFF_BASE_RANGE: u32 = 12;
const BR_CDF_SIZE: u32 = 4;
/// The longest Golomb prefix read: longer ones only come from damaged data.
const MAX_GOLOMB_LENGTH: u32 = 32;

/// The levels of the block being read, as far as the contexts of those before them ask
/// (8.3.2): a row after another, [`LEVELS_STRIDE`] entries apart, and past the largest
/// block's edges the zeros the contexts read there. All are zero between two blocks.
///
/// Each entry holds `min( |Quant|, 15 )` in its low byte and `min( |Quant|, 3 )` in its high
/// one: the sums of both that the two contexts are made of come from adding entries once.
#[derive(Debug, Clone)]
pub(crate) struct Levels {
    entries: Box<[u16; LEVELS]>,
    /// The scan places of the coefficients that aren't zero, from the last one on.
    places: Box<[u16; 1024]>,
}

/// The longest row, 32 entries, and the four after it that contexts reach.
const LEVELS_STRIDE: usize = 36;
/// Room for 36 rows, and a power of two, so that a mask holds an index inside.
const LEVELS: usize = 2048;

impl Levels {
    pub(crate) fn new() -> Self {
        Self {
            entries: Box::new([0; LEVELS]),
            places: Box::new([0; 1024]),
        }
    }
}

/// What the coefficients of one transform block are read under.
struct Shape {
    /// `txSzCtx` and `ptype`.
    size_ctx: usize,
    ptype: usize,
    /// The log2 of the width of the block as coded (`bwl`), and its coded height.
    bwl: usize,
    height: usize,
    tx: usize,
}

/// The sums of the levels after a coefficient (`CLASS` as [`tx_class`] gives it) at `place`:
/// those of `get_coeff_base_ctx( … )` in the high byte, and the ones for `coeff_br` in the
/// low one, the first three of the same places.
#[inline(always)]
fn sums<const CLASS: usize>(entries: &[u16; LEVELS], place: usize) -> (u32, u32) {
    const ROW: usize = LEVELS_STRIDE;
    let entry = |offset: usize| u32::from(at(entries, (place + offset) & (LEVELS - 1)));
    // `Sig_Ref_Diff_Offset` and `Mag_Ref_Offset_With_Tx_Class`.
    let (near, far) = match CLASS {
        0 => (
            entry(1) + entry(ROW) + entry(ROW + 1),
            entry(2) + entry(2 * ROW),
        ),
        1 => (entry(1) + entry(ROW) + entry(2), entry(3) + entry(4)),
        _ => (
            entry(1) + entry(ROW) + entry(2 * ROW),
            entry(3 * ROW) + entry(4 * ROW),
        ),
    };
    ((near + far) >> 8, near & 0xFF)
}

impl Shape {
    /// The context of `coeff_base_eob` for the last coefficient, at scan place `c`.
    fn eob_ctx(&self, c: usize) -> usize {
        let area = self.height << self.bwl;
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
}

/// `get_coeff_base_ctx( … )` for a coefficient before the last, at (`row`, `col`), from the
/// sum of the levels after it; `offsets` is `Coeff_Base_Ctx_Offset` of the transform size.
#[inline(always)]
fn base_ctx<const CLASS: usize>(offsets: &[u8], sum: u32, row: usize, col: usize) -> usize {
    let ctx = ((sum + 1) >> 1).min(4) as usize;
    if CLASS == 0 {
        if row == 0 && col == 0 {
            return 0;
        }
        return ctx + idx(offsets, row.min(4) * 5 + col.min(4));
    }
    let along = if CLASS == 2 { row } else { col };
    ctx + idx(&tables::COEFF_BASE_POS_CTX_OFFSET, along.min(2))
}

/// The context of `coeff_br` at (`row`, `col`), from the sum of the levels after it.
#[inline(always)]
fn br_ctx<const CLASS: usize>(sum: u32, row: usize, col: usize) -> usize {
    let ctx = ((sum + 1) >> 1).min(6) as usize;
    let near = match CLASS {
        0 => row < 2 && col < 2,
        1 => col == 0,
        _ => row == 0,
    };
    if row == 0 && col == 0 {
        ctx
    } else if near {
        ctx + 7
    } else {
        ctx + 14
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

/// The levels of the coefficients at the places of `scan`, from the last one, of which
/// `level` is known up to its `coeff_br`, to the first. Gives how many aren't zero.
///
/// A function of its own, so that the compiler knows the symbols' state, the CDFs and the
/// levels to be apart, and keeps the first in registers.
#[inline(never)]
fn read_levels<S: Symbols, const CLASS: usize>(
    sym: &mut S,
    (base_cdfs, br_cdfs): (&mut [[u16; 5]], &mut [[u16; 5]]),
    levels: &mut Levels,
    shape: &Shape,
    scan: &[u16],
    mut level: u32,
) -> usize {
    let (entries, places) = (&mut *levels.entries, &mut *levels.places);
    let offsets = tables::COEFF_BASE_CTX_OFFSET.get(shape.tx * 25..);
    let offsets = offsets.unwrap_or_default();
    let bwl = shape.bwl;
    let mut found = 0;
    for (c, &pos) in scan.iter().enumerate().rev() {
        let pos = usize::from(pos);
        let (row, col) = (pos >> bwl, pos & ((1 << bwl) - 1));
        let place = row * LEVELS_STRIDE + col;
        let (base_sum, br_sum) = sums::<CLASS>(entries, place);
        if c + 1 < scan.len() {
            let ctx = base_ctx::<CLASS>(offsets, base_sum, row, col);
            level = base_cdfs
                .get_mut(ctx)
                .map_or(0, |cdf| sym.symbol_of_4(cdf) as u32);
        }
        if level > NUM_BASE_LEVELS
            && let Some(cdf) = br_cdfs.get_mut(br_ctx::<CLASS>(br_sum, row, col))
        {
            for _ in 0..COEFF_BASE_RANGE / (BR_CDF_SIZE - 1) {
                let more = sym.symbol_of_4(cdf) as u32;
                level += more;
                if more < BR_CDF_SIZE - 1 {
                    break;
                }
            }
        }
        if level > 0 {
            let entry = level | level.min(3) << 8;
            put(entries, place & (LEVELS - 1), entry as u16);
            put(places, found, c as u16);
            found += 1;
        }
    }
    found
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
    /// their signs. Gives how many aren't zero: their places are in `Levels`.
    fn read_levels<const CLASS: usize>(
        &mut self,
        shape: &Shape,
        scan: &[u16],
        eob: usize,
    ) -> usize {
        let plane_ctx = shape.size_ctx * 2 + shape.ptype;
        let eob_ctx = plane_ctx * 4 + shape.eob_ctx(eob - 1);
        let level = 1 + self.read(cdf::COEFF_BASE_EOB, eob_ctx) as u32;
        let br_plane_ctx = shape.size_ctx.min(tx::T32X32) * 2 + shape.ptype;
        let cdfs = self.cdf.levels(plane_ctx, br_plane_ctx);
        let scan = scan.get(..eob).unwrap_or_default();
        read_levels::<S, CLASS>(&mut self.sym, cdfs, &mut self.levels, shape, scan, level)
    }

    /// The signs and Golomb suffixes of the coefficients, in scan order; the coefficients
    /// are dequantized with them. Gives `culLevel` and `dcCategory`.
    fn read_signs(
        &mut self,
        b: &Block,
        shape: &Shape,
        block: &TxBlock,
        scan: &[u16],
        found: usize,
    ) -> (u8, u8) {
        let dequant = self.dequant(b, block);
        self.tape.coefs(b.plane_tx_type, found);
        let mut cul_level = 0u32;
        let mut dc_category = 0;
        for i in (0..found).rev() {
            let c = usize::from(at(&self.levels.places[..], i));
            let pos = idx(scan, c);
            let (row, col) = (pos >> shape.bwl, pos & ((1 << shape.bwl) - 1));
            let entry = self.levels.entries.get_mut(row * LEVELS_STRIDE + col);
            let mut level = entry.map_or(0, |entry| u32::from(std::mem::take(entry)) & 0xFF);
            let sign = if c == 0 {
                let ctx = self.dc_sign_ctx(block);
                self.read(cdf::DC_SIGN, shape.ptype * 3 + ctx) == 1
            } else {
                self.sym.bool()
            };
            if level > NUM_BASE_LEVELS + COEFF_BASE_RANGE {
                self.to.tools.hit(Tool::Golomb);
                let x = self.read_golomb();
                level = x.wrapping_add(COEFF_BASE_RANGE + NUM_BASE_LEVELS);
            }
            if pos == 0 && level as i32 > 0 {
                dc_category = if sign { 1 } else { 2 };
            }
            level &= 0xFFFFF;
            cul_level = cul_level.saturating_add(level);
            let place = col * COEF_SIDE + row;
            self.tape.coef(place, dequant.coef(pos, level, sign));
        }
        (cul_level.min(63) as u8, dc_category)
    }

    /// `read_golomb( )` and the 1 its callers add.
    #[cold]
    fn read_golomb(&mut self) -> u32 {
        let mut length = 1;
        while self.sym.literal(1) == 0 && length < MAX_GOLOMB_LENGTH {
            length += 1;
        }
        (0..length - 1).fold(1u32, |x, _| (x << 1) | self.sym.literal(1))
    }

    /// `coeffs( plane, startX, startY, txSz )`: reads the block's coefficients, dequantized,
    /// onto the tape.
    pub(crate) fn coeffs(&mut self, b: &mut Block, block: &TxBlock) {
        let tx = block.tx;
        let sqr = idx(&tables::TX_SIZE_SQR, tx);
        let sqr_up = idx(&tables::TX_SIZE_SQR_UP, tx);
        let size_ctx = (sqr + sqr_up + 1) >> 1;
        let ptype = usize::from(block.plane > 0);
        self.sym.hint(Hint::Residual);
        let all_zero_ctx = self.all_zero_ctx(b, block);
        let all_zero = self.read(cdf::TXB_SKIP, size_ctx * 13 + all_zero_ctx) == 1;
        let (mut cul_level, mut dc_category) = (0, 0);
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
                height: tx_height(adjusted),
                tx,
            };
            let class = tx_class(b.plane_tx_type);
            let scan = scan(tx, b.plane_tx_type);
            let eob = self.read_eob(&shape, class).min(scan.len());
            let found = match class {
                0 => self.read_levels::<0>(&shape, scan, eob),
                1 => self.read_levels::<1>(&shape, scan, eob),
                _ => self.read_levels::<2>(&shape, scan, eob),
            };
            (cul_level, dc_category) = self.read_signs(b, &shape, block, scan, found);
            self.count_transform(b, block);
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
    }
}
