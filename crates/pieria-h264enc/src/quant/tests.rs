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
