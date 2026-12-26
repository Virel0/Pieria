//! The inverse transforms against the cosine and sine sums they approximate, and scaling
//! against its formula.

use super::stage::DST;
use super::*;
use crate::plane::Samples;
use pieria_core::Limits;

/// [`super::inverse`] on wider numbers, which these tests work in.
fn inverse(
    kind: Kind,
    coeffs: &[i32],
    residual: &mut [i32],
    middle: &mut [i32],
    log2: u32,
    bit_depth: u32,
    extent: [usize; 2],
) {
    let narrow = |v: &[i32]| -> Vec<i16> { v.iter().map(|&v| v as i16).collect() };
    let (coeffs, mut out, mut room) = (narrow(coeffs), narrow(residual), narrow(middle));
    super::inverse(kind, &coeffs, &mut out, &mut room, log2, bit_depth, extent);
    residual
        .iter_mut()
        .zip(out)
        .for_each(|(r, v)| *r = i32::from(v));
}

/// Scales every level of `coeffs` in place.
fn scale(coeffs: &mut [i32], log2: u32, qp: i32, bit_depth: u32, factors: Option<&[u8]>) {
    let scale = Scale::new(log2, qp, bit_depth, factors);
    for (at, c) in coeffs.iter_mut().enumerate() {
        *c = i32::from(scale.of(*c, at));
    }
}

/// The inverse DCT in floating point: what the integer transform approximates, for
/// coefficients already scaled, at 8 bits (both stages' shifts together divide by 2^19 less
/// the matrix's gain of 64 * sqrt(N) twice).
fn ideal(coeffs: &[i32], n: usize) -> Vec<f64> {
    let basis = |k: usize, i: usize| {
        let scale = if k == 0 {
            (1.0 / n as f64).sqrt()
        } else {
            (2.0 / n as f64).sqrt()
        };
        scale * (std::f64::consts::PI * k as f64 * (2 * i + 1) as f64 / (2 * n) as f64).cos()
    };
    let gain = 64.0 * 64.0 * n as f64 / f64::from(1 << 19);
    let mut out = vec![0.0; n * n];
    for y in 0..n {
        for x in 0..n {
            let mut sum = 0.0;
            for v in 0..n {
                for u in 0..n {
                    sum += f64::from(coeffs[v * n + u]) * basis(u, x) * basis(v, y);
                }
            }
            out[y * n + x] = sum * gain;
        }
    }
    out
}

#[test]
fn the_inverse_dct_follows_the_cosine_transform() {
    for log2 in 2..=5u32 {
        let n = 1usize << log2;
        let mut coeffs = vec![0i32; n * n];
        // A few coefficients, low and high frequencies, each alone and together.
        let places = [
            (0, 0, 640),
            (1, 0, -300),
            (0, 1, 250),
            (n - 1, n - 1, 400),
            (2, 3, -500),
        ];
        for &(x, y, v) in &places {
            coeffs[y * n + x] = v;
        }
        let mut residual = vec![0; n * n];
        let mut middle = vec![0; n * n];
        inverse(
            Kind::Dct,
            &coeffs,
            &mut residual,
            &mut middle,
            log2,
            8,
            [n - 1, n - 1],
        );
        let want = ideal(&coeffs, n);
        for (i, (&got, want)) in residual.iter().zip(&want).enumerate() {
            assert!(
                (f64::from(got) - want).abs() < 2.5,
                "N {n} at {i}: {got} vs {want}"
            );
        }
    }
}

#[test]
fn the_extent_only_skips_zeros() {
    let n = 16;
    let mut coeffs = vec![0i32; n * n];
    coeffs[0] = 500;
    coeffs[n + 2] = -77;
    coeffs[3 * n + 1] = 41;
    let run = |extent| {
        let mut residual = vec![0; n * n];
        // Leftovers of another block in the room between the stages must not matter.
        let mut middle = vec![12345; n * n];
        inverse(
            Kind::Dct,
            &coeffs,
            &mut residual,
            &mut middle,
            4,
            10,
            extent,
        );
        residual
    };
    assert_eq!(run([2, 3]), run([15, 15]));
}

#[test]
fn the_inverse_dst_matches_its_matrix() {
    // One coefficient at (u, v) gives the outer product of rows u and v of the matrix.
    for v in 0..4 {
        for u in 0..4 {
            let mut coeffs = [0i32; 16];
            coeffs[v * 4 + u] = 64;
            let mut residual = [0; 16];
            let mut middle = [0; 16];
            inverse(Kind::Dst, &coeffs, &mut residual, &mut middle, 2, 8, [3, 3]);
            for y in 0..4 {
                for x in 0..4 {
                    let first = (DST[v][y] * 64 + 64) >> 7;
                    let want = (DST[u][x] * first + 2048) >> 12;
                    assert_eq!(residual[y * 4 + x], want, "({u}, {v}) at ({x}, {y})");
                }
            }
        }
    }
}

#[test]
fn transform_skip_and_bypass_keep_the_levels_in_place() {
    let coeffs: Vec<i32> = (0..16).map(|i| i * 3 - 20).collect();
    let mut residual = [0; 16];
    inverse(
        Kind::Bypass,
        &coeffs,
        &mut residual,
        &mut [0; 16],
        2,
        8,
        [3, 3],
    );
    assert_eq!(&residual[..], &coeffs[..]);
    // Skip: d << 7, then the rounding shift by 20 - 8.
    inverse(
        Kind::Skip,
        &coeffs,
        &mut residual,
        &mut [0; 16],
        2,
        8,
        [3, 3],
    );
    for (r, c) in residual.iter().zip(&coeffs) {
        assert_eq!(*r, ((c << 7) + 2048) >> 12);
    }
}

#[test]
fn scaling_follows_8_309() {
    // Flat factors: (level * 16 * levelScale[qp % 6] << (qp / 6) + round) >> (depth + log2 - 5).
    let mut c = [3, -7, 0, 100];
    scale(&mut c, 3, 27, 8, None);
    let want = |l: i64| ((l * 16 * 57 * 16 + 32) >> 6) as i32;
    assert_eq!(c, [want(3), want(-7), 0, want(100)]);
    // A factor of 32 doubles the step; results are clipped to 16 bits.
    let mut c = [5, 30000];
    scale(&mut c, 2, 51, 10, Some(&[32, 32]));
    assert_eq!(c, [((5i64 * 32 * 57 * 256 + 64) >> 7) as i32, 32767]);
}

#[test]
fn scaling_factors_repeat_each_list_entry_over_its_block() {
    let mut lists = ScalingLists::DEFAULT;
    lists.list_4x4[2] = std::array::from_fn(|i| i as u8 + 1);
    lists.list_16x16[4] = std::array::from_fn(|i| i as u8 + 100);
    lists.dc_16x16[4] = 7;
    lists.list_32x32[1] = std::array::from_fn(|i| i as u8 + 50);
    lists.dc_32x32[1] = 9;
    let f = Factors::new(&lists);
    // 4x4, intra Cr: the list in diagonal order, so (0, 1) comes second and (1, 0) third.
    let m = f.of(2, 2, true);
    assert_eq!([m[0], m[4], m[1], m[8]], [1, 2, 3, 4]);
    // 16x16, inter Cb: each entry over 2x2, with the DC apart.
    let m = f.of(4, 1, false);
    assert_eq!([m[0], m[1], m[16], m[17]], [7, 100, 100, 100]);
    assert_eq!([m[2 * 16], m[2 * 16 + 1], m[2], m[3]], [101, 101, 102, 102]);
    // 32x32, inter luma: each entry over 4x4.
    let m = f.of(5, 0, false);
    assert_eq!(
        [m[0], m[3], m[3 * 32 + 3], m[4 * 32], m[4]],
        [9, 50, 50, 51, 52]
    );
    // The defaults elsewhere.
    assert!(
        f.of(3, 0, true)
            .iter()
            .zip(f.of(3, 0, false))
            .any(|(a, b)| a != b)
    );
    assert_eq!(f.of(2, 0, true), &[16; 16]);
}

#[test]
fn a_first_coefficient_alone_adds_what_its_whole_transform_gives() {
    let levels = [
        i16::MIN,
        -9000,
        -700,
        -64,
        -1,
        0,
        1,
        33,
        64,
        650,
        9000,
        i16::MAX,
    ];
    for (bit_depth, log2) in [8, 10]
        .into_iter()
        .flat_map(|b| (2..=5u32).map(move |l| (b, l)))
    {
        let (n, len) = (1usize << log2, 40 * 40);
        let mut plane = Plane::new(40, 40, 0, &Limits::default()).unwrap();
        let any = (0..len).map(|i| (i * 37 % (1 << bit_depth)) as u16);
        plane.samples = if bit_depth == 8 {
            Samples::Bytes(any.map(|v| v as u8).collect())
        } else {
            Samples::Words(any.collect())
        };
        for first in levels {
            let mut coeffs = vec![0; n * n];
            coeffs[0] = first;
            let (mut residual, mut middle) = (vec![0; n * n], vec![0; n * n]);
            let ends = [n - 1, n - 1];
            super::inverse(
                Kind::Dct,
                &coeffs,
                &mut residual,
                &mut middle,
                log2,
                bit_depth,
                ends,
            );
            let (mut want, mut got) = (plane.clone(), plane.clone());
            add(&mut want, 4, 2, n, &residual, bit_depth);
            add_flat(&mut got, 4, 2, n, flat(first, bit_depth), bit_depth);
            for i in 0..len {
                let at = format!("{first} at {bit_depth} bits, {n} across, sample {i}");
                assert_eq!(got.samples.get(i), want.samples.get(i), "{at}");
            }
        }
    }
}
