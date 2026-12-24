use std::collections::VecDeque;

use pieria_core::Limits;

use super::*;
use crate::craft::test_frame;
use crate::plane::Grid;
use crate::restore::LrUnits;
use crate::tile::{Bounds, Scratch, Target};

/// Symbols that are always the same one, or the last of a CDF without so many, and bits that
/// are given.
struct Same {
    symbol: usize,
    bits: VecDeque<bool>,
}

impl Symbols for Same {
    fn symbol(&mut self, cdf: &mut [u16]) -> usize {
        self.symbol.min(cdf.len() - 2)
    }

    fn bool(&mut self) -> bool {
        self.bits.pop_front().unwrap_or_default()
    }
}

/// The bits of a Golomb suffix of `level`.
fn golomb(level: u32) -> impl Iterator<Item = bool> {
    let suffix = level - (NUM_BASE_LEVELS + COEFF_BASE_RANGE);
    let length = 32 - suffix.leading_zeros();
    let prefix = (1..length).map(|_| false);
    prefix.chain((0..length).rev().map(move |bit| suffix >> bit & 1 != 0))
}

/// What reading a block gave: whether the tape has its coefficients as levels, the place and
/// the value of each, and what `level` comes to at place 0, negative, and at place 1.
struct Found {
    as_levels: bool,
    coefs: Vec<(usize, i32)>,
    expected: [i32; 2],
}

/// Reads a block of 32x32 samples with `eob` coefficients from `sym`.
fn read(sym: Same, eob: usize, level: u32) -> Found {
    let mut out = None;
    test_frame(|f| {
        let limits = Limits::default();
        let mut mi = Grid::new(f.mi_cols + 32, f.mi_rows + 32, &limits).unwrap();
        let mut cdef_idx = Grid::new(3, 3, &limits).unwrap();
        let (mut lr, mut tools) = (LrUnits::default(), crate::tools::Tools::default());
        let to = Target {
            mi: &mut mi,
            cdef_idx: &mut cdef_idx,
            lr: &mut lr,
            tools: &mut tools,
        };
        let at = Bounds {
            row_start: 0,
            row_end: f.mi_rows,
            col_start: 0,
            col_end: f.mi_cols,
        };
        let scratch = Scratch::new(f.mi_cols, f.mi_rows, &limits).unwrap();
        let mut tile = Tile::new(*f, sym, cdf::Cdfs::new(0), to, at, scratch);
        let b = Block::plain(f, 0, 0, crate::consts::block::B32X32);
        let block = TxBlock {
            plane: 0,
            x: 0,
            y: 0,
            tx: tx::T32X32,
        };
        let shape = Shape {
            size_ctx: 3,
            ptype: 0,
            tx: block.tx,
        };
        tile.tape.transform(0, [0, 0], block.tx);
        let (scan, _) = scan(block.tx, 0);
        let found = tile.read_levels::<0>(&shape, scan, eob);
        tile.read_signs(&b, &shape, &block, found);
        let quantized = Quantized {
            plane: 0,
            tx: block.tx,
            tx_type: 0,
            lossless: b.lossless,
        };
        let dequant = Dequant::of(f, &quantized, b.q_index);
        let mut reel = tile.tape.reel();
        let (block, words) = reel.transform().unwrap();
        let coefs = if let Some(levels) = reel.levels(&block) {
            let first = levels.first.map(|(level, negative)| (0, level, negative));
            let all = first.into_iter().chain(levels.iter());
            all.map(|(at, level, negative)| (at, dequant.coef(at, level, negative)))
                .collect()
        } else {
            let all = words.iter();
            all.map(|&w| ((w & 1023) as usize, w as i32 >> 10))
                .collect()
        };
        out = Some(Found {
            as_levels: words.is_empty(),
            coefs,
            expected: [dequant.coef(0, level, true), dequant.coef(1, level, false)],
        });
    });
    out.unwrap()
}

#[test]
fn a_block_may_have_all_of_its_coefficients() {
    // Small levels at every place: the tape has no room for the last of 1,024 as levels.
    for (eob, as_levels) in [(1023, true), (1024, false)] {
        let sym = Same {
            symbol: 1,
            bits: VecDeque::new(),
        };
        let found = read(sym, eob, 1);
        assert_eq!((found.as_levels, found.coefs.len()), (as_levels, eob));
        let mut places: Vec<usize> = found.coefs.iter().map(|&(place, _)| place).collect();
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), eob);
        // The last coefficient's level is 2, the others' 1; the first is negative.
        let [first, others] = found.expected;
        assert_eq!(found.coefs[0], (0, first));
        let between = &found.coefs[1..eob - 1];
        assert!(between.iter().all(|&(_, value)| value == others));
    }
}

#[test]
fn levels_keep_20_bits() {
    for level in [0x1_0003, 0xF_FFFF, 0x10_0005, 0x12_0007] {
        let kept = level & 0xF_FFFF;
        // The first coefficient alone, whose sign has a CDF, then with a second one, whose
        // sign is a bit before its suffix.
        let bits = golomb(level).collect();
        let found = read(Same { symbol: 3, bits }, 1, kept);
        assert!(found.as_levels);
        assert_eq!(found.coefs, [(0, found.expected[0])], "{level:x}");
        let bits = golomb(level).chain([false]).chain(golomb(level)).collect();
        let found = read(Same { symbol: 3, bits }, 2, kept);
        assert!(!found.as_levels);
        let values: Vec<i32> = found.coefs.iter().map(|&(_, value)| value).collect();
        assert_eq!(values, found.expected, "{level:x}");
    }
}
