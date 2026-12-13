use pieria_core::Error;

use super::{Conversion, Mastering, pq_eotf, pq_inverse};
use crate::testing::{BT2020_LMS, dm, plain_dm};

/// The matrices profile 8.1 RPUs carry (docs/observations/dolby-vision-rpu.md).
const P81_YCC: [i16; 9] = [9574, 0, 13802, 9574, -1540, -5348, 9574, 17610, 0];
const P81_OFFSET: [u32; 3] = [16_777_216, 134_217_728, 134_217_728];
const IDENTITY_LMS: [i16; 9] = [16384, 0, 0, 0, 16384, 0, 0, 0, 16384];

fn close(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

#[test]
fn pq_runs_both_ways() {
    assert_eq!(pq_eotf(0.0), 0.0);
    assert!(close(pq_eotf(1.0), 1.0, 1e-12));
    // BT.2100's 100 cd/m2 and 1,000 cd/m2 PQ values, as BT.2408 lists them (0.5081, 0.7518).
    assert!(close(pq_inverse(0.01), 0.5081, 5e-5));
    assert!(close(pq_inverse(0.1), 0.7518, 5e-5));
    // ST 2084's inverse EOTF of no light is C1^M2, about 7.3e-7, not 0.
    assert!(close(pq_inverse(0.0), 7.3e-7, 1e-8));
    for k in 1..=100 {
        let e = f64::from(k) / 100.0;
        assert!(close(pq_inverse(pq_eotf(e)), e, 1e-9), "{e}");
    }
    assert_eq!(pq_eotf(-1.0), 0.0);
    assert!(close(pq_eotf(2.0), 1.0, 1e-12));
}

#[test]
fn plain_matrices_pass_codes_through_as_pq_rgb() {
    let c = Conversion::new(&plain_dm(), 12).unwrap();
    // Within 1e-6, as ST 2084's inverse EOTF of no light is about 7.3e-7.
    for code in [0.0, 1.0, 1000.0, 2048.0, 4095.0] {
        let e = code / 4095.0;
        for (got, want) in c.pq_rgb([code, code / 2.0, 4095.0 - code]).iter().zip([
            e,
            code / 2.0 / 4095.0,
            1.0 - e,
        ]) {
            assert!(close(*got, want, 1e-6), "{got} against {want}");
        }
    }
    let [y, cb, cr] = c.ycbcr([2048.0; 3]);
    assert!(close(y, 2048.0 / 4095.0, 1e-12) && close(cb, 0.0, 1e-12) && close(cr, 0.0, 1e-12));
    let [y, cb, cr] = c.ycbcr([4095.0, 0.0, 0.0]);
    assert!(close(y, 0.2627, 1e-6) && close(cr, 0.5, 1e-6) && close(cb, -0.2627 / 1.8814, 1e-6));
}

/// The observation that settles the offsets' scale: with profile 8.1's matrix and offsets, a
/// 12-bit narrow-range black (256) and grey (chroma 2048) come out as R'G'B' 0 and neutral,
/// and white (3760) as 1 within the matrix's rounding, only when each offset is a fraction of
/// 2^12 codes at 2^28 and a code is taken over 4095.
#[test]
fn profile_81_offsets_put_black_at_zero_at_2_to_the_28() {
    let c = Conversion::new(&dm(P81_YCC, P81_OFFSET, IDENTITY_LMS), 12).unwrap();
    let black = c.lms_pq([256.0, 2048.0, 2048.0]);
    assert!(black.iter().all(|v| v.abs() < 1e-12), "{black:?}");
    let white = c.lms_pq([3760.0, 2048.0, 2048.0]);
    assert!(white.iter().all(|v| close(*v, 1.0, 1e-4)), "{white:?}");
    // Read at 2^30, the same integers would be a black of 64 codes and a chroma middle of 512,
    // and black would come out far from 0.
    let at_30 = dm(P81_YCC, P81_OFFSET.map(|o| o / 4), IDENTITY_LMS);
    let off = Conversion::new(&at_30, 12)
        .unwrap()
        .lms_pq([256.0, 2048.0, 2048.0]);
    assert!(off.iter().all(|v| v.abs() > 0.05), "{off:?}");
}

#[test]
fn ten_bit_signals_scale_the_offsets_with_the_depth() {
    let c = Conversion::new(&dm(P81_YCC, P81_OFFSET, IDENTITY_LMS), 10).unwrap();
    let black = c.lms_pq([64.0, 512.0, 512.0]);
    assert!(black.iter().all(|v| v.abs() < 1e-12), "{black:?}");
}

/// The inverse of a 3 x 3 matrix, by Cramer's rule.
fn inverse(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let [[a, b, c], [d, e, f], [g, h, i]] = m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ]
    .map(|row| row.map(|x| x / det))
}

fn times(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn of(values: [i16; 9]) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|r| [0, 1, 2].map(|k| f64::from(values[3 * r + k]) / 16384.0))
}

/// The RPU's matrix takes the picture's LMS (here with US 9,936,199 B2's cross-talk, c = 0.02)
/// to LMS without it, and BT.2020's LMS matrix is undone after it.
#[test]
fn the_rpu_lms_matrix_then_bt2020s_give_linear_rgb() {
    let c = 0.02;
    let cross = [
        [1.0 - 2.0 * c, c, c],
        [c, 1.0 - 2.0 * c, c],
        [c, c, 1.0 - 2.0 * c],
    ];
    let undo = inverse(cross).map(|row| row.map(|x| (x * 16384.0).round() as i16));
    let undo: [i16; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|k| undo[k / 3][k % 3]);
    let conv = Conversion::new(&dm([8192, 0, 0, 0, 8192, 0, 0, 0, 8192], [0; 3], undo), 12);
    let conv = conv.unwrap();
    for rgb in [
        [0.01, 0.002, 0.0005],
        [0.0, 0.0, 0.0],
        [0.3, 0.3, 0.3],
        [0.001, 0.05, 0.02],
    ] {
        let lms = times(of(BT2020_LMS), rgb);
        let crossed = times(inverse(of(undo)), lms);
        let codes = crossed.map(|l| pq_inverse(l) * 4095.0);
        for (got, want) in conv.linear(codes).iter().zip(rgb) {
            assert!(close(*got, want, 1e-9), "{got} against {want}");
        }
    }
}

#[test]
fn colours_outside_bt2020_are_clipped_before_pq() {
    let lms = dm([8192, 0, 0, 0, 8192, 0, 0, 0, 8192], [0; 3], IDENTITY_LMS);
    let c = Conversion::new(&lms, 12).unwrap();
    // Pure L: BT.2020's LMS matrix undone gives some primary below 0.
    let pure = [4095.0, 0.0, 0.0];
    assert!(c.linear(pure).iter().any(|v| *v < 0.0));
    let rgb = c.pq_rgb(pure);
    assert!(rgb.iter().all(|v| (0.0..=1.0).contains(v)), "{rgb:?}");
    assert!(rgb.iter().any(|v| *v < 1e-6));
}

#[test]
fn bad_depths_are_refused_and_a_zero_lms_matrix_gives_black() {
    for bits in [0, 8, 11, 14, 16, 255] {
        assert!(matches!(
            Conversion::new(&plain_dm(), bits),
            Err(Error::Unsupported { .. })
        ));
    }
    let zero = Conversion::new(
        &dm([8192, 0, 0, 0, 8192, 0, 0, 0, 8192], [0; 3], [0; 9]),
        12,
    );
    assert_eq!(zero.unwrap().linear([4095.0; 3]), [0.0; 3]);
}

#[test]
fn extreme_matrices_and_codes_give_finite_values() {
    let worst = dm(
        [i16::MIN; 9],
        [u32::MAX; 3],
        [i16::MAX, i16::MIN, 1, 0, 1, 0, 0, 0, 1],
    );
    let c = Conversion::new(&worst, 12).unwrap();
    for code in [0.0, 4095.0, 65_535.0] {
        assert!(c.linear([code; 3]).iter().all(|v| v.is_finite()));
        assert!(c.ycbcr([code; 3]).iter().all(|v| v.is_finite()));
    }
}

#[test]
fn mastering_luminance_comes_from_the_pq_codes() {
    let mut d = plain_dm();
    d.source_max_pq = 4095;
    d.source_min_pq = 0;
    let m = Mastering::of(&d);
    assert!(close(m.peak, 10_000.0, 1e-6) && m.black == 0.0);
    // 3079 of 4095 is PQ's 1,000 cd/m2 rounded; 62 is CCM's default black, about 0.005 cd/m2.
    d.source_max_pq = 3079;
    d.source_min_pq = 62;
    let m = Mastering::of(&d);
    assert!(close(m.peak, 1000.0, 1.0), "{}", m.peak);
    assert!(close(m.black, 0.005, 0.0005), "{}", m.black);
    d.source_max_pq = u16::MAX;
    assert!(close(Mastering::of(&d).peak, 10_000.0, 1e-6));
}

/// An RPU for another kind of stream: HLG, or Y'CbCr (profile 8) or a reserved colour space.
#[test]
fn only_pq_ipt_signals_are_taken() {
    for eotf in [0, 1, 2, 18, 65_534] {
        let mut d = plain_dm();
        d.signal_eotf = eotf;
        assert!(
            matches!(Conversion::new(&d, 12), Err(Error::Unsupported { .. })),
            "{eotf}"
        );
    }
    for space in [0, 1, 3] {
        let mut d = plain_dm();
        d.signal_color_space = space;
        assert!(
            matches!(Conversion::new(&d, 12), Err(Error::Unsupported { .. })),
            "{space}"
        );
    }
    assert!(Conversion::new(&plain_dm(), 12).is_ok());
}
