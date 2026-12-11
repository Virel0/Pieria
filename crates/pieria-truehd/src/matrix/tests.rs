//! Crafted streams with matrices, dither and noise, decoded as ffmpeg's decoder decoded the same
//! streams (`docs/observations/truehd-decoding.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use crate::craft::{self, Bits, RestartFields, raw};

const X0: [i64; 8] = [100, 101, -100, -101, 3, -3, 0, 7];
const X1: [i64; 8] = [1, 1, 1, -1, 3, -3, 5, -7];
/// 1, 1/2 and 1/4 with 14 fractional bits.
const ONE: i64 = 1 << 14;
const HALF: i64 = 1 << 13;
const QUARTER: i64 = 1 << 12;

use crate::craft::MatrixFields as Matrix;

/// The first eight samples of both channels, coded as `x0` and `x1` in 16 bits less the
/// quantisation steps, with `bypass` bits for each sample ahead of them, through `matrices`.
fn through(
    matrices: &[Matrix<'_>],
    shifts: Option<&[i64]>,
    steps: [i64; 2],
    (x0, x1): (&[i64], &[i64]),
    bypass: &[&[i64]],
) -> Result<[Vec<i32>; 2], pieria_core::Error> {
    let m = craft::matrices(matrices, 4, false);
    let channels = [Some(raw(16)), Some(raw(16))];
    let head = craft::header(Some(8), Some(&m), shifts, Some(&steps), &channels);
    let mut data = Bits::default();
    let bits = [16 - steps[0] as u32, 16 - steps[1] as u32];
    for i in 0..8 {
        for b in bypass {
            data.put(b[i], 1);
        }
        data.put(x0[i] + (1 << (bits[0] - 1)), bits[0]);
        data.put(x1[i] + (1 << (bits[1] - 1)), bits[1]);
    }
    let quiet = u32::try_from(bypass.len()).unwrap();
    let unit = craft::unit_of(&RestartFields::default(), &head, &data, 8, quiet);
    craft::decode(&[unit]).map(|[a, b]| [a[..8].to_vec(), b[..8].to_vec()])
}

fn plain(matrices: &[Matrix<'_>]) -> [Vec<i32>; 2] {
    through(matrices, None, [0, 0], (&X0, &X1), &[]).unwrap()
}

#[test]
fn sums_the_channels_rounding_down() {
    let out = plain(&[(0, false, &[(0, ONE), (1, HALF)], 0)]);
    assert_eq!(out[0], [100, 101, -100, -102, 4, -5, 2, 3]);
    let out = plain(&[(0, false, &[(1, HALF)], 0)]);
    assert_eq!(out[0], [0, 0, 0, -1, 1, -2, 2, -4]);
    let out = plain(&[(1, false, &[(1, ONE), (0, QUARTER)], 0)]);
    assert_eq!(out[1], [26, 26, -24, -27, 3, -4, 5, -6]);
    // In order, each on what the one before left.
    let out = plain(&[
        (0, false, &[(0, ONE), (1, ONE)], 0),
        (1, false, &[(1, ONE), (0, -HALF)], 0),
    ]);
    assert_eq!(out[0], [101, 102, -99, -102, 6, -6, 5, 0]);
    assert_eq!(out[1], [-50, -50, 50, 50, 0, 0, 2, -7]);
}

#[test]
fn rounds_to_the_quantisation_step_and_shifts_up() {
    let x0 = [50, 51, -50, -51, 3, -3, 0, 7];
    let m: &[Matrix<'_>] = &[(0, false, &[(0, ONE), (1, HALF)], 0)];
    let out = through(m, None, [1, 0], (&x0, &X1), &[]).unwrap();
    assert_eq!(out[0], [100, 102, -100, -104, 6, -8, 2, 10]);
    let out = through(m, None, [2, 0], (&x0, &X1), &[]).unwrap();
    assert_eq!(out[0], [200, 204, -200, -208, 12, -16, 0, 24]);
    let out = through(m, Some(&[3, 0]), [0, 0], (&x0, &X1), &[]).unwrap();
    assert_eq!(out[0], [400, 408, -400, -416, 32, -40, 16, 24]);
    assert_eq!(out[1], X1.map(|x| x as i32));
    // Negative output shifts were never observed.
    assert!(through(&[], Some(&[-1, 0]), [0, 0], (&X0, &X1), &[]).is_err());
}

#[test]
fn adds_the_bypassed_bits_in_matrix_order() {
    let x0 = [50, 51, -50, -51, 3, -3, 0, 7];
    let first = [0, 1, 0, 1, 1, 0, 1, 0];
    let second = [1, 1, 0, 0, 1, 1, 0, 0];
    let m: &[Matrix<'_>] = &[(0, true, &[(0, -2 * ONE)], 0)];
    let out = through(m, None, [0, 0], (&x0, &X1), &[&first]).unwrap();
    assert_eq!(out[0], [-100, -101, 100, 103, -5, 6, 1, -14]);
    let m: &[Matrix<'_>] = &[(0, true, &[(0, ONE)], 0), (1, true, &[(1, ONE)], 0)];
    let out = through(m, None, [0, 0], (&x0, &X1), &[&first, &second]).unwrap();
    let plus = |x: &[i64], b: &[i64]| {
        x.iter()
            .zip(b)
            .map(|(x, b)| (x + b) as i32)
            .collect::<Vec<_>>()
    };
    assert_eq!(out[0], plus(&x0, &first));
    assert_eq!(out[1], plus(&X1, &second));
}

/// The first `n` samples of both channels of two access units of silence whose matrices copy
/// the dither (sync word 0x31EA) or noise (0x31EB) into them.
fn random(
    sync: i64,
    seed: i64,
    dither_shift: i64,
    matrices: &[Matrix<'_>],
    n: usize,
) -> [Vec<i32>; 2] {
    let noise = sync == 0x31EB;
    let m = craft::matrices(matrices, if noise { 2 } else { 4 }, noise);
    let head = craft::header(
        Some(40),
        Some(&m),
        None,
        None,
        &[Some(raw(0)), Some(raw(0))],
    );
    let restart = RestartFields {
        sync,
        seed,
        dither_shift,
        ..RestartFields::default()
    };
    let first = craft::unit_of(&restart, &head, &Bits::default(), 40, 0);
    let mut seg = Bits::default();
    seg.flag(false).flag(true);
    let second = craft::unit(&seg, false);
    let out = craft::decode(&[first, second]).unwrap();
    [out[0][..n].to_vec(), out[1][..n].to_vec()]
}

#[test]
fn draws_two_dither_channels_from_the_seed() {
    let copy: &[Matrix<'_>] = &[(0, false, &[(2, ONE)], 0), (1, false, &[(3, ONE)], 0)];
    let out = random(0x31EA, 12345, 0, copy, 44);
    assert_eq!(
        out[0][..12],
        [0, 114, -36, 6, 69, 81, 30, 67, 102, -49, -72, -59]
    );
    assert_eq!(
        out[1][..12],
        [96, 24, 98, -96, -91, -30, -37, -117, 101, 85, 75, 98]
    );
    // On into the next access unit, a sample at a time.
    assert_eq!(out[0][40..], [-110, 69, 95, 63]);
    assert_eq!(out[1][40..], [-57, -108, -18, 68]);
    let out = random(0x31EA, 12345, 3, copy, 4);
    assert_eq!(out[0], [0, 912, -288, 48]);
    let out = random(0x31EA, (1 << 23) - 1, 0, copy, 6);
    assert_eq!(out[0], [-1, -64, 15, 3, 0, 62]);
}

#[test]
fn adds_noise_from_the_table_by_matrix() {
    let both: &[Matrix<'_>] = &[(0, false, &[(0, ONE)], 15), (1, false, &[(1, ONE)], 15)];
    let out = random(0x31EB, 12345, 0, both, 12);
    let up = |v: &[i32]| v.iter().map(|x| x * 256).collect::<Vec<_>>();
    assert_eq!(
        out[0],
        up(&[31, 13, 28, 43, 83, 23, 50, 74, 50, 37, 67, 29])
    );
    assert_eq!(
        out[1],
        up(&[67, 45, 13, 48, 64, 40, 25, 83, 20, 50, -8, 27])
    );
    // One matrix takes the last one's values; the next access unit draws 64 more.
    let one: &[Matrix<'_>] = &[(0, false, &[(0, ONE)], 15)];
    let out = random(0x31EB, 12345, 0, one, 48);
    assert_eq!(out[0][..8], up(&[67, 45, 13, 48, 64, 40, 25, 83]));
    assert_eq!(out[0][40..], up(&[18, 69, 29, 30, 50, 55, 53, 40]));
}

#[test]
fn rounds_noise_with_the_sum_and_adds_none_at_shift_0() {
    for (shift, expected) in [
        (0, [0, 0, 0, 0, 0, 0, 0, 0]),
        (1, [1, 1, 0, 1, 1, 1, 0, 1]),
        (2, [2, 1, 0, 2, 2, 1, 1, 3]),
    ] {
        let m = craft::matrices(&[(0, false, &[(0, HALF)], shift)], 2, true);
        let head = craft::header(
            Some(8),
            Some(&m),
            None,
            None,
            &[Some(raw(16)), Some(raw(16))],
        );
        let mut data = Bits::default();
        for _ in 0..8 {
            data.put(1 + (1 << 15), 16).put(1 << 15, 16);
        }
        let restart = RestartFields {
            sync: 0x31EB,
            seed: 12345,
            ..RestartFields::default()
        };
        let unit = craft::unit_of(&restart, &head, &data, 8, 0);
        assert_eq!(craft::decode(&[unit]).unwrap()[0][..8], expected, "{shift}");
    }
}
