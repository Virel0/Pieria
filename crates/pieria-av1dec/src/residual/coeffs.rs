//! A transform block's coefficients (5.11.39) and the contexts they are read with (8.3.2).

use pieria_av1_tables as tables;

use super::TxBlock;
use super::scans::{LEVELS_STRIDE, Place, scan};
use crate::block::Block;
use crate::cdf;
use crate::consts::{
    block_height, block_width, subsampled_size, tx, tx_height, tx_height_log2, tx_width,
    tx_width_log2,
};
use crate::ec::{Hint, Symbols};
use crate::recon::{Dequant, Quantized};
use crate::simd::symbols::{self, Cdf4, Four, Job};
use crate::tape::MOST_LEVELS;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{idx, put};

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
    /// The coefficients that aren't zero, from the last one on, with their levels.
    found: Box<[Place; MOST]>,
    /// Whether one of the block's, not counting the first in the scan, may have a suffix.
    large: bool,
}

/// The coefficients of the largest block.
const MOST: usize = 1024;
/// Room for a coefficient at any place [`Place::level`] can give, and for [`REACH`] after it.
const LEVELS: usize = 2048 + REACH;
/// How far from a coefficient the ones its contexts read lie, itself included.
const REACH: usize = 4 * LEVELS_STRIDE + 1;

impl Levels {
    pub(crate) fn new() -> Self {
        Self {
            entries: Box::new([0; LEVELS]),
            found: Box::new([Place::default(); MOST]),
            large: false,
        }
    }
}

/// What the coefficients of one transform block are read under.
struct Shape {
    /// `txSzCtx` and `ptype`.
    size_ctx: usize,
    ptype: usize,
    tx: usize,
}

/// The sums of the levels after a coefficient (`CLASS` as `tx_class` gives it), those at
/// `after` from its own on: those of `get_coeff_base_ctx( … )` in the high byte, and the ones
/// for `coeff_br` in the low one, the first three of the same places.
#[inline(always)]
fn sums<const CLASS: usize>(after: &[u16; REACH]) -> (u32, u32) {
    const ROW: usize = LEVELS_STRIDE;
    let entry = |offset: usize| u32::from(after.get(offset).copied().unwrap_or_default());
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

/// The context of `coeff_base_eob` for the last coefficient, at scan place `c` of `area`.
fn eob_ctx(c: usize, area: usize) -> usize {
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

/// Entries `from` to `to` of a plane's line of contexts.
fn part(lines: &[Vec<u8>; 3], plane: usize, from: usize, to: usize) -> &[u8] {
    let line = lines.get(plane).map_or(&[][..], |v| v);
    line.get(from..to.max(from)).unwrap_or_default()
}

/// The level of a coefficient, of which `level` was read before its sign, with its Golomb
/// suffix (`read_golomb( )`) if it has one, which `golombs` counts. It has up to 32 bits: the
/// caller masks it.
#[inline(always)]
fn whole_level<S: Symbols>(sym: &mut S, level: u32, golombs: &mut u32) -> u32 {
    if level <= NUM_BASE_LEVELS + COEFF_BASE_RANGE {
        return level;
    }
    *golombs += 1;
    let mut length = 1;
    while !sym.bool() && length < MAX_GOLOMB_LENGTH {
        length += 1;
    }
    let suffix = (1..length).fold(1u32, |x, _| (x << 1) | u32::from(sym.bool()));
    suffix.wrapping_add(COEFF_BASE_RANGE + NUM_BASE_LEVELS)
}

/// One kind of context along the top and the left of a transform block.
struct Sides<'a> {
    above: &'a [u8],
    left: &'a [u8],
}

/// Reads the levels of a block's coefficients, from the last one to the first, before their
/// signs. Gives how many aren't zero: they are in `Levels::found`.
struct ReadLevels<'a, S, const CLASS: usize> {
    sym: &'a mut S,
    with: With<'a, CLASS>,
    /// The coefficients in scan order up to the last one that isn't zero.
    scan: &'a [Place],
    /// The last one's level, known up to its `coeff_br`.
    last: u32,
}

/// What the levels of a block are read with, and kept in.
struct With<'a, const CLASS: usize> {
    base_cdfs: &'a mut [Cdf4; 42],
    br_cdfs: &'a mut [Cdf4; 21],
    levels: &'a mut Levels,
    /// As `Levels::large`.
    large: bool,
}

impl<const CLASS: usize> With<'_, CLASS> {
    /// Reads the level of the coefficient at `place`, known up to its `coeff_br` if it is the
    /// `last` one, and keeps it if it isn't zero, `found` being those kept before it. `FIRST`
    /// says whether it is the first of the scan.
    #[inline(always)]
    fn level<S: Symbols, F: Four, const FIRST: bool>(
        &mut self,
        sym: &mut S,
        four: F,
        place: Place,
        last: Option<u32>,
        found: usize,
    ) -> usize {
        let near = self.levels.entries.get_mut(place.level()..);
        let Some(near) = near.and_then(|near| near.first_chunk_mut::<REACH>()) else {
            return found;
        };
        let (base_sum, br_sum) = sums::<CLASS>(near);
        let mut level = last.unwrap_or_else(|| {
            // `get_coeff_base_ctx( … )`.
            let ctx = if FIRST && CLASS == 0 {
                0
            } else {
                ((base_sum + 1) >> 1).min(4) as usize + place.base()
            };
            let cdf = self.base_cdfs.get_mut(ctx);
            cdf.map_or(0, |cdf| sym.symbol_of_4(four, cdf))
        });
        // The level in both halves of an entry, neither held back below 3.
        let mut entry = level * 0x101;
        if level > NUM_BASE_LEVELS {
            let ctx = ((br_sum + 1) >> 1).min(6) as usize + place.br();
            if let Some(cdf) = self.br_cdfs.get_mut(ctx) {
                for _ in 0..COEFF_BASE_RANGE / (BR_CDF_SIZE - 1) {
                    let more = sym.symbol_of_4(four, cdf);
                    level += more;
                    if more < BR_CDF_SIZE - 1 {
                        break;
                    }
                }
            }
            entry = level | 3 << 8;
            self.large |= !FIRST && level > NUM_BASE_LEVELS + COEFF_BASE_RANGE;
        }
        let [own, ..] = near;
        *own = entry as u16;
        if let Some(slot) = self.levels.found.get_mut(found) {
            *slot = place.with(level);
        }
        found + usize::from(level > 0)
    }
}

impl<S: Symbols, const CLASS: usize> Job for ReadLevels<'_, S, CLASS> {
    type Out = (usize, bool);

    #[inline(always)]
    fn run<F: Four>(self, four: F) -> (usize, bool) {
        let (mut with, level) = (self.with, self.last);
        let Some((&last, before)) = self.scan.split_last() else {
            return (0, false);
        };
        self.sym.held(|sym| {
            let Some((&first, between)) = before.split_first() else {
                let found = with.level::<S, F, true>(sym, four, last, Some(level), 0);
                return (found, false);
            };
            let mut found = with.level::<S, F, false>(sym, four, last, Some(level), 0);
            for &place in between.iter().rev() {
                found = with.level::<S, F, false>(sym, four, place, None, found);
            }
            let found = with.level::<S, F, true>(sym, four, first, None, found);
            (found, with.large)
        })
    }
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

    /// The levels of the coefficients up to the `eob`-th in the order of `scan`, before their
    /// signs. Gives how many aren't zero.
    fn read_levels<const CLASS: usize>(
        &mut self,
        shape: &Shape,
        scan: &[Place],
        eob: usize,
    ) -> usize {
        let plane_ctx = shape.size_ctx * 2 + shape.ptype;
        let eob_ctx = plane_ctx * 4 + eob_ctx(eob - 1, scan.len());
        let last = 1 + self.read(cdf::COEFF_BASE_EOB, eob_ctx) as u32;
        let br_plane_ctx = shape.size_ctx.min(tx::T32X32) * 2 + shape.ptype;
        let Some((base_cdfs, br_cdfs)) = self.cdf.levels(plane_ctx, br_plane_ctx) else {
            return 0;
        };
        let (found, large) = symbols::run(ReadLevels::<S, CLASS> {
            sym: &mut self.sym,
            with: With {
                base_cdfs,
                br_cdfs,
                levels: &mut self.levels,
                large: false,
            },
            scan: scan.get(..eob).unwrap_or_default(),
            last,
        });
        self.levels.large = large;
        found
    }

    /// The signs and Golomb suffixes of the coefficients, in scan order; the coefficients
    /// are dequantized with them, unless their levels go on the tape. Gives `culLevel` and
    /// `dcCategory`.
    fn read_signs(&mut self, b: &Block, shape: &Shape, block: &TxBlock, found: usize) -> (u8, u8) {
        let small = !self.levels.large && found <= MOST_LEVELS;
        let quantized = Quantized {
            plane: block.plane,
            tx: block.tx,
            tx_type: b.plane_tx_type,
            lossless: b.lossless,
        };
        let dequant = Dequant::of(&self.f, &quantized, b.q_index);
        if small {
            self.tape.levels(b.plane_tx_type, found);
        } else {
            self.tape.coefs(b.plane_tx_type, found);
        }
        let (mut cul_level, mut dc_category, mut golombs) = (0, 0, 0);
        // The sign of the first of all, if it isn't zero, is read with a CDF.
        let last = found.checked_sub(1).and_then(|i| self.levels.found.get(i));
        let first = last.copied().filter(|place| place.coef() == 0);
        if let Some(place) = first {
            let ctx = self.dc_sign_ctx(block);
            let sign = self.read(cdf::DC_SIGN, shape.ptype * 3 + ctx) == 1;
            let level = whole_level(&mut self.sym, place.held(), &mut golombs);
            if level as i32 > 0 {
                dc_category = if sign { 1 } else { 2 };
            }
            cul_level = level & 0xFFFFF;
            if small {
                self.tape.first_level(cul_level, sign);
            } else {
                self.tape.coef(0, dequant.coef(0, cul_level, sign));
            }
        }
        let Levels {
            entries,
            found: all,
            ..
        } = &mut self.levels;
        put(&mut entries[..], 0, 0);
        let rest = all.get(..found - usize::from(first.is_some()));
        let rest = rest.unwrap_or_default().iter().rev();
        let tape = &mut self.tape;
        self.sym.held(|sym| {
            if small {
                tape.more_levels(rest.map(|&place| {
                    put(&mut entries[..], place.level(), 0);
                    cul_level += place.held();
                    (place.coef(), place.held(), sym.bool())
                }));
                return;
            }
            tape.more_coefs(rest.map(|&place| {
                put(&mut entries[..], place.level(), 0);
                let sign = sym.bool();
                let level = whole_level(sym, place.held(), &mut golombs) & 0xFFFFF;
                // At most 1,024 levels of 20 bits.
                cul_level += level;
                (place.coef(), dequant.coef(place.coef(), level, sign))
            }));
        });
        for _ in 0..golombs {
            self.to.tools.hit(Tool::Golomb);
        }
        (cul_level.min(63) as u8, dc_category)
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
            let shape = Shape {
                size_ctx,
                ptype,
                tx,
            };
            let (scan, class) = scan(tx, b.plane_tx_type);
            let eob = self.read_eob(&shape, class).min(scan.len());
            let found = match class {
                0 => self.read_levels::<0>(&shape, scan, eob),
                1 => self.read_levels::<1>(&shape, scan, eob),
                _ => self.read_levels::<2>(&shape, scan, eob),
            };
            (cul_level, dc_category) = self.read_signs(b, &shape, block, found);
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

#[cfg(test)]
mod tests;
