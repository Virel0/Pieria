//! The filter against its twin, over blocks at random and at the edges of their ranges.

use super::*;
use crate::simd::tests::Random;

/// Filters a block both ways.
fn both<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
) {
    let (mut got, mut want) = ([[0; 8]; 8], [[0; 8]; 8]);
    filter::<W, PRI, SEC>(block, pri, sec, &mut got);
    filter_twin::<W, PRI, SEC>(block, pri, sec, &mut want);
    for (got, want) in got.iter().zip(&want).take(block.height) {
        assert_eq!(
            got[..W],
            want[..W],
            "{W} wide, {PRI} {SEC}, {pri:?} {sec:?}"
        );
    }
}

#[test]
fn a_block_filtered_is_the_twin_s() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let stride = 24;
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    for round in 0..rounds {
        let most = [2, 256, 1024][round % 3];
        let lines: Vec<u16> = (0..stride * 14)
            .map(|_| match random.below(8) {
                0 => ABSENT,
                1 => 0,
                2 => most as u16 - 1,
                _ => random.below(most) as u16,
            })
            .collect();
        // The block's own samples are in the frame.
        let mut lines = lines;
        let from = 3 * stride + 8;
        for row in 0..8 {
            for s in &mut lines[from + row * stride..][..8] {
                *s = (*s).min(most as u16 - 1);
            }
        }
        let mut place =
            || (random.below(5) as isize - 2) * stride as isize + random.below(5) as isize - 2;
        let mut pri = Taps {
            places: [[place()], [place()]],
            weights: [[4, 2], [3, 3]][round & 1],
            strength: 0,
            shift: 0,
        };
        let mut sec = Taps {
            places: [[place(), place()], [place(), place()]],
            weights: [2, 1],
            strength: 0,
            shift: 0,
        };
        (pri.strength, pri.shift) = (random.below(61) as u16, random.below(9) as u32);
        (sec.strength, sec.shift) = (random.below(17) as u16, random.below(9) as u32);
        for height in [4, 8] {
            let block = Block {
                lines: &lines,
                stride,
                from,
                height,
            };
            both::<8, true, true>(&block, &pri, &sec);
            both::<8, true, false>(&block, &pri, &sec);
            both::<8, false, true>(&block, &pri, &sec);
            both::<4, true, true>(&block, &pri, &sec);
            both::<4, true, false>(&block, &pri, &sec);
            both::<4, false, true>(&block, &pri, &sec);
        }
    }
}
