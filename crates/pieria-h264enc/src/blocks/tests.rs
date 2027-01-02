use super::*;
use crate::quant::tests::{one_way_4, one_way_8, widest};

/// The samples and the prediction that leave the residual `r`.
fn apart<const N: usize>(r: [[i16; N]; N]) -> [[[u8; N]; N]; 2] {
    [1, -1].map(|sign| r.map(|row| row.map(|v| (sign * v).max(0) as u8)))
}

/// The levels `out` holds in scan order, by raster place.
fn placed<const N: usize>(out: &[i16], scan: &[u8; N]) -> [i16; N] {
    let mut levels = [0; N];
    for (&p, &l) in scan.iter().zip(out) {
        levels[usize::from(p)] = l;
    }
    levels
}

#[test]
fn no_sum_of_a_blocks_passes_16_bits() {
    // Blocks that a search found to pass them when quantised as others are.
    let four = [[1, 1, -1, -1], [1, 1, 1, -1], [1, 1, 1, -1], [1, -1, 1, 1]];
    let [source_4, prediction_4] = apart(four.map(|row| row.map(|s: i16| 255 * s)));
    let mut eight = [[-255, -255, -255, -255, -255, -255, 255, -255]; 8];
    eight[3] = [255; 8];
    for (row, column) in [(0, 0), (0, 2), (0, 7), (1, 4), (6, 2), (7, 1)] {
        eight[row][column] = -127;
    }
    // This one does from 46 on.
    let row = [-255, 255, 255, 255, 255, -255, 255, -255];
    let mut finer = [1, 1, 1, -1, -1, 1, 1, -1].map(|sign| row.map(|v: i16| sign * v));
    finer[0] = [-127, 255, -255, 255, 127, -255, 255, -255];
    finer[1] = [-255, 255, 127, 255, 127, -255, 255, -255];
    for qp in 42..=51 {
        for quant in [Quant::new(qp, true), Quant::new(qp, false)] {
            let mut out = Vec::new();
            code_4x4(&source_4, &prediction_4, &quant, &mut out).unwrap();
            let d = quant.scaled_4x4(&placed(&out, &ZIGZAG_4X4));
            let most = widest(&d, one_way_4);
            assert!(most < 1 << 15, "4x4 at {qp}: {most}");
            for [source, prediction] in [eight, finer].map(apart) {
                out.clear();
                code_8x8(&source, &prediction, &quant, &mut out).unwrap();
                let d = quant.scaled_8x8(&placed(&out, &ZIGZAG_8X8));
                let most = widest(&d, one_way_8);
                assert!(most < 1 << 15, "8x8 at {qp}: {most}");
            }
        }
    }
}

#[test]
fn no_sum_of_a_16x16_macroblocks_passes_16_bits() {
    // Black predicted white and the other way around, a bit a sample: a macroblock that a
    // search found to pass them when its means and its other coefficients are held apart.
    let lines: [u16; 16] = [
        0x4444, 0x0000, 0x1111, 0x4444, 0x4444, 0x0000, 0x1111, 0x4444, 0x4464, 0x0020, 0x1171,
        0x4444, 0x4444, 0x0000, 0x1111, 0x4444,
    ];
    let samples = |white: u16| {
        let row = |line: u16| std::array::from_fn(|i| 255 * u8::from(line >> i & 1 == white));
        lines.map(row)
    };
    let (source, prediction): ([[u8; 16]; 16], _) = (samples(1), samples(0));
    for qp in 42..=51 {
        let quant = Quant::new(qp, true);
        let (mut picture, mut out) = (prediction, Vec::new());
        let pattern = code_16x16(&source, &mut picture, (&quant, true), &mut out);
        // What a decoder makes of the levels.
        let mut blocks = out.as_chunks::<16>().0.iter();
        let mut next = |bit: u32| {
            let coded = pattern.nonzero >> bit & 1 == 1;
            let levels = coded.then(|| placed(blocks.next().unwrap(), &ZIGZAG_4X4));
            levels.unwrap_or_default()
        };
        let means = next(LUMA_DC_BIT).map(i32::from);
        let means = quant.scaled_luma_dc(&hadamard_4x4(&means));
        for (x, y) in BLOCK_XY {
            let mut d = quant.scaled_4x4(&next((4 * y + x) as u32));
            d[0] = means[4 * y + x];
            let most = widest(&d, one_way_4);
            assert!(most < 1 << 15, "at {qp}: {most}");
        }
    }
}

#[test]
fn no_level_costs_less_than_the_least() {
    // Blocks go without a transform by this: were a level cheaper, they would lose it.
    let mut least = u32::MAX;
    for size in [16, 64] {
        for at in 0..64 {
            for level in [1, -1, 2] {
                let mut levels = [0; 64];
                levels[at] = level;
                least = least.min(level_bits(&levels, size));
            }
        }
    }
    assert_eq!(least, LEAST_BITS);
}

#[test]
fn the_last_level_is_found_in_blocks_of_any_length() {
    for length in [0, 1, 4, 7, 8, 15, 16, 17, 63, 64] {
        assert_eq!(last_level(&vec![0; length]), None);
        for last in 0..length {
            // One level, and others before it or none.
            for before in [0, 1, 3] {
                let mut block = vec![0i16; length];
                block[last] = -1;
                (0..last)
                    .step_by(5 - before)
                    .filter(|_| before > 0)
                    .for_each(|at| block[at] = 2);
                assert_eq!(last_level(&block), Some(last), "{block:?}");
            }
        }
    }
}
