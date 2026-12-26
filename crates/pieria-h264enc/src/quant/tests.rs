use super::*;
use crate::transform::{add_4x4, add_8x8, forward_4x4, forward_8x8};

#[test]
fn multipliers_are_the_published_ones() {
    // Malvar, Hallapuro, Karczewicz and Kerofsky, "Low-complexity transform and quantization
    // in H.264/AVC" (2003), table of MF for 4x4 blocks.
    let expected = [
        [13107, 5243, 8066],
        [11916, 4660, 7490],
        [10082, 4194, 6554],
        [9362, 3647, 5825],
        [8192, 3355, 5243],
        [7282, 2893, 4559],
    ];
    for (f, e) in FACTORS.iter().zip(&expected) {
        assert_eq!([f.by_4x4[0], f.by_4x4[5], f.by_4x4[1]], *e);
    }
}

/// A residual of `n` samples from a generator, within 255 either way.
fn residual<const N: usize>(seed: u32, spread: i32) -> [[i16; N]; N] {
    let mut s = seed.wrapping_mul(2_654_435_761) | 1;
    std::array::from_fn(|_| {
        std::array::from_fn(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            ((s >> 8) as i32 % (2 * spread + 1) - spread) as i16
        })
    })
}

#[test]
fn a_block_comes_back_within_its_step() {
    // The error of a sample comes from every coefficient's, each at most two thirds of a step
    // off: over a block its mean square stays under the step's, about 0.625 · 2^(QP / 6).
    for qp in 0..=51u8 {
        let q = Quant::new(qp, true);
        let step = 0.6875 * 2f64.powf(f64::from(qp) / 6.0);
        for seed in 1..40 {
            let r = residual::<4>(seed, 100);
            let levels = q.levels_4x4(&forward_4x4(&r));
            let grey = [[128u8; 4]; 4];
            let back = add_4x4(&q.scaled_4x4(&levels), &grey);
            let e = error(&r, &back);
            assert!(e <= (step * step).max(0.6), "4x4 at {qp}: {e} over {step}");
            let r = residual::<8>(seed, 100);
            let levels = q.levels_8x8(&forward_8x8(&r));
            let grey = [[128u8; 8]; 8];
            let back = add_8x8(&q.scaled_8x8(&levels), &grey);
            let e = error(&r, &back);
            assert!(e <= (step * step).max(0.6), "8x8 at {qp}: {e} over {step}");
        }
    }
}

/// The mean square difference of the residual `r` and what `back` holds past grey.
fn error<const N: usize>(r: &[[i16; N]; N], back: &[[u8; N]; N]) -> f64 {
    let mut sum = 0f64;
    for (r, b) in r.iter().flatten().zip(back.iter().flatten()) {
        sum += f64::from(i32::from(*b) - 128 - i32::from(*r)).powi(2);
    }
    sum / (N * N) as f64
}

/// `d` through the inverse transform's one dimension, and the largest magnitude on the way in
/// 8.5.12.2's variables.
pub(crate) fn one_way_4([d0, d1, d2, d3]: [i32; 4], most: &mut i32) -> [i32; 4] {
    let e = [d0 + d2, d0 - d2, (d1 >> 1) - d3, d1 + (d3 >> 1)];
    let f = [e[0] + e[3], e[1] + e[2], e[1] - e[2], e[0] - e[3]];
    for v in [d0, d1, d2, d3].iter().chain(&e).chain(&f) {
        *most = v.abs().max(*most);
    }
    f
}

/// The same in 8.5.13.2's.
fn one_way_8(d: [i32; 8], most: &mut i32) -> [i32; 8] {
    let e = [
        d[0] + d[4],
        d[5] - d[3] - d[7] - (d[7] >> 1),
        d[0] - d[4],
        d[1] + d[7] - d[3] - (d[3] >> 1),
        (d[2] >> 1) - d[6],
        d[7] - d[1] + d[5] + (d[5] >> 1),
        d[2] + (d[6] >> 1),
        d[3] + d[5] + d[1] + (d[1] >> 1),
    ];
    let f = [
        e[0] + e[6],
        e[1] + (e[7] >> 2),
        e[2] + e[4],
        e[3] + (e[5] >> 2),
        e[2] - e[4],
        (e[3] >> 2) - e[5],
        e[0] - e[6],
        e[7] - (e[1] >> 2),
    ];
    let pairs = [(0, 7), (2, 5), (4, 3), (6, 1)];
    let g = std::array::from_fn(|i| match pairs.get(i) {
        Some(&(a, b)) => f[a] + f[b],
        None => f[pairs[7 - i].0] - f[pairs[7 - i].1],
    });
    for v in d.iter().chain(&e).chain(&f).chain(&g) {
        *most = v.abs().max(*most);
    }
    g
}

/// The largest magnitude on the way through both dimensions, the last sum's rounding counted.
pub(crate) fn widest<const N: usize>(d: &[i32], one: fn([i32; N], &mut i32) -> [i32; N]) -> i32 {
    let mut most = 0;
    let rows: [[i32; N]; N] =
        std::array::from_fn(|i| one(std::array::from_fn(|j| d[N * i + j]), &mut most));
    for j in 0..N {
        one(rows.map(|row| row[j]), &mut most);
    }
    most + 32
}

/// Black predicted white and the other way around, by `signs` of the rows and columns, but for
/// the samples `right` that are predicted well.
fn opposite<const N: usize>(signs: usize, right: u64) -> [[i16; N]; N] {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| match (signs >> i ^ signs >> (N + j)) & 1 {
            _ if right >> (N * i + j) & 1 == 1 => 0,
            0 => 255,
            _ => -255,
        })
    })
}

#[test]
fn no_sum_of_a_decoders_passes_16_bits() {
    // Blocks that a search found to pass them when quantised as others are.
    let four = [[1, 1, -1, -1], [1, 1, 1, -1], [1, 1, 1, -1], [1, -1, 1, 1]];
    let four = four.map(|row| row.map(|s: i16| 255 * s));
    let mut eight = [[-255, -255, -255, -255, -255, -255, 255, -255]; 8];
    eight[3] = [255; 8];
    for (row, column) in [(0, 0), (0, 2), (0, 7), (1, 4), (6, 2), (7, 1)] {
        eight[row][column] = -127;
    }
    for qp in 48..=51 {
        for q in [Quant::new(qp, true), Quant::new(qp, false)] {
            let d = q.scaled_4x4(&q.levels_4x4(&forward_4x4(&four)));
            let m = widest(&d, one_way_4);
            assert!(m < 1 << 15, "4x4 at {qp}: {m}");
            let d = q.scaled_8x8(&q.levels_8x8(&forward_8x8(&eight)));
            let m = widest(&d, one_way_8);
            assert!(m < 1 << 15, "8x8 at {qp}: {m}");
        }
    }
    let mut most = [0; 3];
    for qp in 42..=51u8 {
        for q in [Quant::new(qp, true), Quant::new(qp, false)] {
            for signs in 0..256 {
                for right in std::iter::once(0).chain((0..16).map(|p| 1 << p)) {
                    let levels = q.levels_4x4(&forward_4x4(&opposite(signs, right)));
                    let d = q.scaled_4x4(&levels);
                    most[0] = widest(&d, one_way_4).max(most[0]);
                    // With a mean coded by itself, as Intra_16x16 has it, off by what it can be.
                    let mean = d[0].signum() * 28_000;
                    let mut d = q.scaled_4x4(&q.narrowed(levels, Some(mean)));
                    d[0] = mean;
                    most[2] = widest(&d, one_way_4).max(most[2]);
                }
            }
            for n in 0..2_000 {
                let signs = (n * 40_503) & 0xffff;
                let levels = q.levels_8x8(&forward_8x8(&opposite(signs, 0)));
                most[1] = widest(&q.scaled_8x8(&levels), one_way_8).max(most[1]);
            }
        }
    }
    assert!(most.iter().all(|&m| m < 1 << 15), "{most:?}");
    assert!(most.iter().all(|&m| m > 27_000), "{most:?}");
}
