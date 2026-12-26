use super::*;
use crate::quant::tests::{one_way_4, widest};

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
            let mut levels = [0; 16];
            if pattern.nonzero >> bit & 1 == 1 {
                for (&p, &l) in ZIGZAG_4X4.iter().zip(blocks.next().unwrap()) {
                    levels[usize::from(p)] = l;
                }
            }
            levels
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
