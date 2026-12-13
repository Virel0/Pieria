use pieria_core::Error;
use pieria_headers::dolby_vision::rpu::{Coef, Piece};

use super::{ChromaPiece, Composer, Mapping, Regression};
use crate::testing::{DENOM, coef, frame, identity, mmr, poly, sequence};

fn composer(bl: u8, hdr: u8, f: &pieria_headers::dolby_vision::rpu::Frame) -> Composer {
    Composer::new(&sequence(bl, hdr, DENOM), f).unwrap()
}

/// Luma alone mapped by `pieces` between `pivots`; chroma the identity.
fn luma_only(pivots: Vec<u16>, pieces: Vec<Piece>) -> Composer {
    let one = || vec![poly(&[0.0, 1.0])];
    composer(
        10,
        12,
        &frame(
            [pivots, vec![0, 1023], vec![0, 1023]],
            [pieces, one(), one()],
        ),
    )
}

#[test]
fn the_identity_scales_10_bits_to_12() {
    let c = composer(10, 12, &identity());
    assert_eq!((c.bl_bit_depth(), c.hdr_bit_depth()), (10, 12));
    for s in 0..1024u16 {
        assert_eq!(c.luma(s), 4 * s);
        assert_eq!(c.chroma([0, s, 1023 - s]), [4 * s, 4 * (1023 - s)]);
    }
}

#[test]
fn the_identity_keeps_10_bits_and_scales_8_bits() {
    let c = composer(10, 10, &identity());
    for s in 0..1024u16 {
        assert_eq!(c.luma(s), s);
    }
    let one = || vec![poly(&[0.0, 1.0])];
    let eight = frame(
        [vec![0, 255], vec![0, 255], vec![0, 255]],
        [one(), one(), one()],
    );
    let c = composer(8, 12, &eight);
    for s in 0..256u16 {
        assert_eq!(c.luma(s), 16 * s);
        assert_eq!(c.chroma([0, s, s]), [16 * s, 16 * s]);
    }
}

/// CCM's polynomial, worked out exactly for 1/8 + x/2 + x^2/4 with x = s/1024: its fixed
/// point sum over 2^(4 + denom) is (2^17 + 512 s + s^2 / 4) / 16.
#[test]
fn a_second_order_polynomial_is_exact() {
    let c = luma_only(vec![0, 1023], vec![poly(&[0.125, 0.5, 0.25])]);
    for s in 0..1024u64 {
        let v = (4 * 131_072 + 2048 * s + s * s) / 64;
        let h = ((v + 8) >> 4).min(4095);
        assert_eq!(u64::from(c.luma(s as u16)), h, "sample {s}");
    }
}

#[test]
fn mapped_values_clip_at_both_ends() {
    let c = luma_only(vec![0, 1023], vec![poly(&[-0.5, 0.25])]);
    assert_eq!(c.luma(0), 0);
    assert_eq!(c.luma(1023), 0);
    let c = luma_only(vec![0, 1023], vec![poly(&[0.5, 2.0])]);
    assert_eq!(c.luma(0), 2048);
    assert_eq!(c.luma(1023), 4095);
}

#[test]
fn pivots_choose_the_piece_and_clamp_the_ends() {
    // Pivots at 100, 512 and 1012; the identity on both pieces, offset on the second.
    let c = luma_only(
        vec![100, 412, 500],
        vec![poly(&[0.0, 1.0]), poly(&[0.25, 1.0])],
    );
    assert_eq!(c.luma(0), 400, "below the first pivot: clamped to it");
    assert_eq!(c.luma(100), 400);
    assert_eq!(c.luma(511), 4 * 511);
    assert_eq!(c.luma(512), 1024 + 4 * 512, "at a pivot: the next piece");
    assert_eq!(c.luma(1011), 4095);
    let c = luma_only(
        vec![100, 412, 500],
        vec![poly(&[0.0, 1.0]), poly(&[0.0, 1.0])],
    );
    assert_eq!(c.luma(1012), 4 * 1012);
    assert_eq!(
        c.luma(1023),
        4 * 1012,
        "above the last pivot: the last piece, clamped"
    );
}

#[test]
fn seventeen_pivots_give_sixteen_pieces() {
    let mut pivots = vec![0u16];
    pivots.extend([64u16; 15]);
    pivots.push(63);
    let pieces = (0..16).map(|k| poly(&[f64::from(k) / 16.0, 0.0])).collect();
    let c = luma_only(pivots, pieces);
    for s in 0..1024u16 {
        assert_eq!(c.luma(s), 256 * (s / 64), "sample {s}");
    }
}

/// The 21 regression terms of CCM 5.4.2.3.3, in its order, for x = s / 2^bits: the first
/// order's seven, then their squares, then their cubes.
fn terms(x: [f64; 3]) -> [f64; 21] {
    let first = [
        x[0],
        x[1],
        x[2],
        x[0] * x[1],
        x[0] * x[2],
        x[1] * x[2],
        x[0] * x[1] * x[2],
    ];
    let mut all = [0.0; 21];
    for (k, t) in first.iter().enumerate() {
        all[k] = *t;
        all[7 + k] = t * t;
        all[14 + k] = t * t * t;
    }
    all
}

/// Each regression term alone, with its coefficient 1, against the term worked out in floats:
/// within one code, as each term is truncated to 20 fractional bits on the way.
#[test]
fn each_regression_term_is_its_product() {
    let values = [0u16, 1, 77, 300, 511, 512, 700, 1000, 1023];
    for k in 0..21 {
        let mut orders = [[0.0; 7]; 3];
        orders[k / 7][k % 7] = 1.0;
        let chroma = || vec![mmr(0.0, &orders)];
        let f = frame(
            [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
            [vec![poly(&[0.0, 1.0])], chroma(), chroma()],
        );
        let c = composer(10, 12, &f);
        for &a in &values {
            for &b in &values {
                for &d in &values {
                    let x = [a, b, d].map(|v| f64::from(v) / 1024.0);
                    let want = (terms(x)[k] * 4096.0).min(4095.0);
                    let got = c.chroma([a, b, d]);
                    for g in got {
                        assert!(
                            (f64::from(g) - want).abs() <= 1.0,
                            "term {k} at {a}, {b}, {d}: {g} against {want}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_regression_mixes_its_terms_and_constant() {
    let orders = [
        [0.5, 0.25, -0.125, 0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ];
    let f = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [
            vec![poly(&[0.0, 1.0])],
            vec![mmr(0.125, &orders)],
            vec![mmr(0.5, &orders[..1])],
        ],
    );
    let c = composer(10, 12, &f);
    for (s0, s1, s2) in [
        (0u16, 0u16, 0u16),
        (1023, 512, 256),
        (512, 1023, 0),
        (100, 900, 1023),
    ] {
        let x = [s0, s1, s2].map(|v| f64::from(v) / 1024.0);
        let mix = 0.5 * x[0] + 0.25 * x[1] - 0.125 * x[2];
        let want = [0.125 + mix, 0.5 + mix].map(|v| (v * 4096.0).clamp(0.0, 4095.0));
        let got = c.chroma([s0, s1, s2]);
        for (g, w) in got.iter().zip(want) {
            assert!((f64::from(*g) - w).abs() <= 1.0, "{got:?} against {want:?}");
        }
    }
    // A constant alone is exact: 1/2 of 16 bits, rounded to 12.
    let f = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [
            vec![poly(&[0.0, 1.0])],
            vec![mmr(0.5, &[[0.0; 7]])],
            vec![mmr(0.5, &[[0.0; 7]])],
        ],
    );
    assert_eq!(composer(10, 12, &f).chroma([5, 6, 7]), [2048, 2048]);
}

#[test]
fn a_regression_clamps_each_input_to_its_own_pivots() {
    let only_s1 = [[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
    let only_s0 = [[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
    let f = frame(
        [vec![200, 600], vec![100, 800], vec![0, 1023]],
        [
            vec![poly(&[0.0, 1.0])],
            vec![mmr(0.0, &only_s1)],
            vec![mmr(0.0, &only_s0)],
        ],
    );
    let c = composer(10, 12, &f);
    assert_eq!(c.chroma([0, 0, 0]), [400, 800]);
    assert_eq!(c.chroma([1023, 1023, 0]), [3600, 3200]);
    assert_eq!(c.chroma([500, 500, 0]), [2000, 2000]);
}

#[test]
fn samples_past_the_base_layer_depth_are_its_largest() {
    let c = composer(10, 12, &identity());
    assert_eq!(c.luma(u16::MAX), 4092);
    assert_eq!(c.chroma([u16::MAX; 3]), [4092, 4092]);
}

fn refused(f: &pieria_headers::dolby_vision::rpu::Frame, bl: u8, hdr: u8) -> Error {
    Composer::new(&sequence(bl, hdr, DENOM), f).unwrap_err()
}

#[test]
fn what_ccm_does_not_allow_is_refused() {
    let mut floats = sequence(10, 12, DENOM);
    floats.coefficient_data_type = 1;
    assert!(matches!(
        Composer::new(&floats, &identity()),
        Err(Error::Unsupported { .. })
    ));
    for (bl, hdr) in [(12, 12), (9, 12), (16, 12), (10, 8), (10, 14), (10, 16)] {
        assert!(matches!(
            refused(&identity(), bl, hdr),
            Error::Unsupported { .. }
        ));
    }
    let one = || vec![poly(&[0.0, 1.0])];
    let past = frame(
        [vec![0, 1024], vec![0, 1023], vec![0, 1023]],
        [one(), one(), one()],
    );
    assert!(matches!(refused(&past, 10, 12), Error::Invalid { .. }));
    let summed = frame(
        [vec![0, 600, 424], vec![0, 1023], vec![0, 1023]],
        [vec![poly(&[0.0, 1.0]), poly(&[0.0, 1.0])], one(), one()],
    );
    assert!(matches!(refused(&summed, 10, 12), Error::Invalid { .. }));
    let luma_mmr = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [vec![mmr(0.0, &[[0.0; 7]])], one(), one()],
    );
    assert!(matches!(refused(&luma_mmr, 10, 12), Error::Invalid { .. }));
    let linear = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [
            one(),
            vec![Piece::Linear(vec![coef(0.0, DENOM), coef(1.0, DENOM)])],
            one(),
        ],
    );
    assert!(matches!(
        refused(&linear, 10, 12),
        Error::Unsupported { .. }
    ));
    let short = frame(
        [vec![0, 512, 511], vec![0, 1023], vec![0, 1023]],
        [one(), one(), one()],
    );
    assert!(matches!(refused(&short, 10, 12), Error::Invalid { .. }));
    let lone = frame(
        [vec![0], vec![0, 1023], vec![0, 1023]],
        [vec![], one(), one()],
    );
    assert!(matches!(refused(&lone, 10, 12), Error::Invalid { .. }));
}

#[test]
fn coefficients_outside_their_ranges_are_refused() {
    let with = |luma: Piece, chroma: Piece| {
        frame(
            [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
            [vec![luma], vec![chroma.clone()], vec![chroma]],
        )
    };
    let poly_int = |int: i64| Piece::Polynomial {
        order_minus1: 0,
        coefs: vec![Coef { int, frac: 0 }, Coef { int: 0, frac: 0 }],
    };
    let mmr_int = |int: i64| Piece::Mmr {
        order_minus1: 0,
        constant: Coef { int, frac: 0 },
        coefs: vec![[Coef::default(); 7]],
    };
    let fine = poly(&[0.0, 1.0]);
    for int in [-64, 63] {
        assert!(
            Composer::new(&sequence(10, 12, DENOM), &with(poly_int(int), fine.clone())).is_ok()
        );
    }
    for int in [-65, 64, i64::MIN, i64::MAX] {
        assert!(matches!(
            refused(&with(poly_int(int), fine.clone()), 10, 12),
            Error::Invalid { .. }
        ));
    }
    for int in [-65_536, 65_535] {
        assert!(Composer::new(&sequence(10, 12, DENOM), &with(fine.clone(), mmr_int(int))).is_ok());
    }
    for int in [-65_537, 65_536, i64::MIN, i64::MAX] {
        assert!(matches!(
            refused(&with(fine.clone(), mmr_int(int)), 10, 12),
            Error::Invalid { .. }
        ));
    }
    let wide_frac = Piece::Polynomial {
        order_minus1: 0,
        coefs: vec![
            Coef {
                int: 0,
                frac: 1 << DENOM,
            },
            Coef::default(),
        ],
    };
    assert!(matches!(
        refused(&with(wide_frac, fine.clone()), 10, 12),
        Error::Invalid { .. }
    ));
    let cubic = Piece::Polynomial {
        order_minus1: 1,
        coefs: vec![Coef::default(); 4],
    };
    assert!(matches!(
        refused(&with(cubic, fine.clone()), 10, 12),
        Error::Invalid { .. }
    ));
    let quartic_mmr = Piece::Mmr {
        order_minus1: 2,
        constant: Coef::default(),
        coefs: vec![[Coef::default(); 7]; 4],
    };
    assert!(matches!(
        refused(&with(fine, quartic_mmr), 10, 12),
        Error::Invalid { .. }
    ));
}

/// Every coefficient at the end of its range, with 0 and 32 fractional bits, over every
/// sample: nothing overflows, and every output is a 12-bit code.
#[test]
fn extreme_coefficients_stay_in_range() {
    for denom in [0u8, 1, 23, 32] {
        let top = if denom == 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << denom) - 1
        };
        for (pi, mi) in [(-64i64, -65_536i64), (63, 65_535)] {
            let p = Coef { int: pi, frac: top };
            let m = Coef { int: mi, frac: top };
            let luma = Piece::Polynomial {
                order_minus1: 1,
                coefs: vec![p; 3],
            };
            let chroma = Piece::Mmr {
                order_minus1: 2,
                constant: m,
                coefs: vec![[m; 7]; 3],
            };
            let f = frame(
                [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
                [vec![luma], vec![chroma.clone()], vec![chroma]],
            );
            let c = Composer::new(&sequence(10, 12, denom), &f).unwrap();
            for s in (0..1024u16).step_by(31).chain([1023]) {
                assert!(c.luma(s) <= 4095);
                for got in c.chroma([s, 1023 - s, s / 2]) {
                    assert!(got <= 4095);
                }
            }
        }
    }
}

/// One regression piece for both chroma components, from `(int, frac)` coefficient pairs at 23
/// fractional bits, over pivots 0 and 1023.
fn exact_mmr(constant: (i64, u64), orders: &[[(i64, u64); 7]]) -> Composer {
    let c = |(int, frac): (i64, u64)| Coef { int, frac };
    let piece = Piece::Mmr {
        order_minus1: (orders.len() - 1) as u8,
        constant: c(constant),
        coefs: orders.iter().map(|o| o.map(c)).collect(),
    };
    let f = frame(
        [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
        [vec![poly(&[0.0, 1.0])], vec![piece.clone()], vec![piece]],
    );
    composer(10, 12, &f)
}

/// The 16-bit mapped value (before 5.4.3.3's rounding) of P's regression at `s`.
fn mapped(c: &Composer, s: [u16; 3]) -> i64 {
    match c.components[1].pieces.first() {
        Some(Mapping::Mmr { constant, coefs }) => c.mmr(*constant, coefs, s.map(i64::from)),
        _ => unreachable!("the piece is a regression"),
    }
}

/// Samples at the edges and in between, with all three inputs different.
const SAMPLES: [[u16; 3]; 8] = [
    [0, 0, 0],
    [1023, 1023, 1023],
    [1023, 0, 1023],
    [512, 1023, 1],
    [777, 333, 999],
    [1, 2, 3],
    [1000, 10, 500],
    [300, 700, 900],
];

/// Regressions of each order with every coefficient non-zero, against values worked out with a
/// separate transcription of CCM 5.4.2.3.3's pseudo-code, to the last bit of the 16-bit mapped
/// value. The third order's set tells apart other truncation orders: cubes taken as one product
/// shifted by 40, the square of the triple product taken before its truncation, and rounding
/// the final shift. (Computing the triple product as `((t1 * t2) >> 20) * t3 >> 20` gives the
/// same bits at 8 and 10 bits, as both intermediate products are exact.)
#[test]
fn regressions_match_ccm_bit_for_bit() {
    let order1 = exact_mmr(
        (0, 6_227_939),
        &[[
            (0, 6_524_720),
            (-2, 2_200_882),
            (2, 313_587),
            (2, 5_731_168),
            (-3, 603_077),
            (-3, 2_093_656),
            (1, 7_608_489),
        ]],
    );
    let order2 = exact_mmr(
        (0, 7_756_929),
        &[
            [
                (1, 2_149_906),
                (-3, 4_031_638),
                (2, 2_228_379),
                (-1, 3_099_599),
                (1, 4_345_525),
                (0, 1_905_580),
                (-3, 8_097_354),
            ],
            [
                (-3, 5_233_841),
                (-2, 2_640_819),
                (-2, 4_908_526),
                (-2, 7_466_377),
                (-2, 2_839_800),
                (2, 5_133_693),
                (-2, 4_440_807),
            ],
        ],
    );
    let order3 = exact_mmr(
        (0, 7_438_858),
        &[
            [
                (-1, 1_398_065),
                (-1, 2_587_384),
                (-2, 3_697_471),
                (-2, 1_261_652),
                (-3, 7_239_591),
                (-1, 4_129_289),
                (-2, 2_033_226),
            ],
            [
                (3, 7_767_580),
                (0, 1_349_378),
                (1, 4_214_105),
                (-2, 5_275_520),
                (2, 5_120_671),
                (3, 7_678_634),
                (1, 4_569_377),
            ],
            [
                (-3, 1_297_020),
                (-2, 262_219),
                (0, 3_383_772),
                (0, 6_967_020),
                (-2, 5_586_796),
                (0, 2_087_318),
                (1, 4_529_043),
            ],
        ],
    );
    let want: [(&Composer, [i64; 8]); 3] = [
        (
            &order1,
            [
                48_655, 47_899, 41_450, 48_135, 54_801, 48_873, 65_535, 2_602,
            ],
        ),
        (
            &order2,
            [60_601, 0, 34_061, 0, 8_267, 60_792, 63_000, 17_235],
        ),
        (
            &order3,
            [58_116, 45_324, 40_676, 0, 0, 57_675, 13_490, 2_360],
        ),
    ];
    for (order, (c, values)) in want.iter().enumerate() {
        for (s, v) in SAMPLES.iter().zip(values) {
            assert_eq!(mapped(c, *s), *v, "order {} at {s:?}", order + 1);
            // And 5.4.3.3's rounding to 12 bits on top.
            let h = ((v + 8) >> 4).min(4095) as u16;
            assert_eq!(c.chroma(*s)[0], h, "order {} at {s:?}", order + 1);
        }
    }
}

#[test]
fn chroma_handling_the_composer_lacks_is_refused() {
    let mut explicit = sequence(10, 12, DENOM);
    explicit.chroma_resampling_explicit_filter = true;
    assert!(matches!(
        Composer::new(&explicit, &identity()),
        Err(Error::Unsupported { .. })
    ));
    for format in [1, 2, 3, u64::MAX] {
        let mut f = identity();
        f.mapping_chroma_format_idc = format;
        assert!(
            matches!(refused(&f, 10, 12), Error::Unsupported { .. }),
            "{format}"
        );
    }
}

/// What a processor evaluating regression itself is given agrees with the composer.
#[test]
fn the_parts_given_out_agree_with_the_composer() {
    let orders = [[0.5, 0.25, -0.125, 0.0, 0.0, 0.0, 0.0]];
    let f = frame(
        [vec![0, 1023], vec![100, 400, 500], vec![0, 1023]],
        [
            vec![poly(&[0.0, 1.0])],
            vec![poly(&[0.25, 0.5]), mmr(0.125, &orders)],
            vec![mmr(0.5, &orders)],
        ],
    );
    let c = composer(10, 12, &f);
    assert_eq!(c.coefficient_log2_denom(), DENOM);
    assert_eq!(c.pivot_bounds(1), Some([100, 1000]));
    assert_eq!(c.pivot_bounds(3), None);
    for s in [0u16, 100, 499, 500, 1023, u16::MAX] {
        let got = c.chroma_piece(1, s).unwrap();
        if s < 500 {
            assert_eq!(got, ChromaPiece::Value(c.chroma([0, s, 0])[0]), "{s}");
        } else {
            assert_eq!(got, ChromaPiece::Regression(1), "{s}");
        }
        assert_eq!(c.chroma_piece(2, s), Some(ChromaPiece::Regression(0)));
    }
    let r = c.regressions(1);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0], None);
    let Some(Regression { constant, coefs }) = &r[1] else {
        unreachable!("the second piece is a regression")
    };
    assert_eq!(*constant, 1 << (DENOM - 3));
    assert_eq!(coefs.len(), 1);
    assert_eq!(coefs[0][1], 1 << (DENOM - 2));
    assert!(c.regressions(5).is_empty());
}
