use super::{Refs, coefficients, signed_subexp, unit_symbol};
use crate::ec::SymbolWriter;
use crate::ec::tests::{Lcg, SymbolReader};
use crate::restore::sgr::params;
use crate::restore::{Unit, kind};
use crate::tables::{
    SGRPROJ_XQD_MAX, SGRPROJ_XQD_MIN, WIENER_TAPS_K, WIENER_TAPS_MAX, WIENER_TAPS_MIN,
};

/// `L( n )`, as the decoder reads it.
fn literal(r: &mut SymbolReader<'_>, n: u32) -> u32 {
    (0..n).fold(0, |x, _| (x << 1) | u32::from(r.bool()))
}

/// `NS( n )` (4.10.10), as the decoder reads it.
fn ns(r: &mut SymbolReader<'_>, n: u32) -> u32 {
    let w = 32 - n.leading_zeros();
    let m = (1 << w) - n;
    let v = literal(r, w - 1);
    if v < m {
        return v;
    }
    let extra = literal(r, 1);
    (v << 1) - m + extra
}

/// `decode_signed_subexp_with_ref_bool( low, high, k, r )` (5.11.58).
fn read_subexp(rd: &mut SymbolReader<'_>, low: i32, high: i32, k: u32, r: i32) -> i32 {
    let mx = (high - low) as u32;
    let r = (r - low) as u32;
    // decode_subexp_bool( mx, k ).
    let (mut i, mut mk) = (0u32, 0u32);
    let v = loop {
        let b2 = if i > 0 { k + i - 1 } else { k };
        let a = 1 << b2;
        if mx <= mk + 3 * a {
            break ns(rd, mx - mk) + mk;
        }
        if literal(rd, 1) == 1 {
            i += 1;
            mk += a;
        } else {
            break literal(rd, b2) + mk;
        }
    };
    let inverse = |r: u32, v: u32| {
        if v > 2 * r {
            v
        } else if v & 1 == 1 {
            r - ((v + 1) >> 1)
        } else {
            r + (v >> 1)
        }
    };
    let x = if r << 1 <= mx {
        inverse(r, v)
    } else {
        mx - 1 - inverse(mx - 1 - r, v)
    };
    x as i32 + low
}

#[test]
fn coefficients_read_back_against_any_reference() {
    let mut rng = Lcg(31);
    let ranges = [
        (-5, 11, 1),
        (-23, 9, 2),
        (-17, 47, 3),
        (-96, 32, 4),
        (-32, 96, 4),
    ];
    for _ in 0..400 {
        let mut w = SymbolWriter::new(true, usize::MAX);
        let mut sent = Vec::new();
        let mut bits = 0u32;
        for _ in 0..1 + rng.below(20) {
            let (low, high, k) = ranges[rng.below(5) as usize];
            let span = (high - low) as u32;
            let r = low + rng.below(span) as i32;
            let x = low + rng.below(span) as i32;
            signed_subexp(&mut w, (low, high), k, r, x);
            signed_subexp(&mut bits, (low, high), k, r, x);
            sent.push((low, high, k, r, x));
        }
        let data = w.finish().unwrap();
        let mut rd = SymbolReader::new(&data, true);
        for (low, high, k, r, x) in sent {
            assert_eq!(
                read_subexp(&mut rd, low, high, k, r),
                x,
                "{low} {high} {k} {r}"
            );
        }
        assert!(bits > 0);
    }
}

/// `read_lr_unit( )` (5.11.58) without its type, as the decoder reads it.
fn read_unit(rd: &mut SymbolReader<'_>, wiener: bool, chroma: bool, refs: &mut Refs) -> Unit {
    if wiener {
        let mut c = [[0; 3]; 2];
        for (pass, coeffs) in c.iter_mut().enumerate() {
            for j in usize::from(chroma)..3 {
                let v = read_subexp(
                    rd,
                    WIENER_TAPS_MIN[j],
                    WIENER_TAPS_MAX[j] + 1,
                    WIENER_TAPS_K[j],
                    refs.wiener[pass][j],
                );
                coeffs[j] = v;
                refs.wiener[pass][j] = v;
            }
        }
        return Unit::Wiener(c);
    }
    let set = literal(rd, 4) as usize;
    let [r0, _, r1, _] = params(set);
    let mut xqd = [0; 2];
    for (i, radius) in [r0, r1].into_iter().enumerate() {
        let (min, max) = (SGRPROJ_XQD_MIN[i], SGRPROJ_XQD_MAX[i]);
        let v = if radius != 0 {
            read_subexp(rd, min, max + 1, 4, refs.sgr[i])
        } else if i == 1 {
            (128 - refs.sgr[0]).clamp(min, max)
        } else {
            0
        };
        xqd[i] = v;
        refs.sgr[i] = v;
    }
    Unit::Sgr { set, xqd }
}

#[test]
fn units_read_back_in_order() {
    // Sequences of units of one plane, each against the references the units before it
    // left, as the decoder keeps them.
    let mut rng = Lcg(77);
    for case in 0..200 {
        let chroma = case % 3 == 0;
        let mut units = Vec::new();
        for _ in 0..1 + rng.below(12) {
            let unit = if rng.below(2) == 0 {
                Unit::Wiener(std::array::from_fn(|_| {
                    std::array::from_fn(|j| {
                        if chroma && j == 0 {
                            0
                        } else {
                            let span = (WIENER_TAPS_MAX[j] - WIENER_TAPS_MIN[j] + 1) as u32;
                            WIENER_TAPS_MIN[j] + rng.below(span) as i32
                        }
                    })
                }))
            } else {
                let set = rng.below(16) as usize;
                let [r0, _, r1, _] = params(set);
                let x0 = if r0 == 0 {
                    0
                } else {
                    -96 + rng.below(128) as i32
                };
                let x1 = if r1 == 0 {
                    (128 - x0).clamp(-32, 95)
                } else {
                    -32 + rng.below(128) as i32
                };
                Unit::Sgr { set, xqd: [x0, x1] }
            };
            units.push(unit);
        }
        let mut w = SymbolWriter::new(true, usize::MAX);
        let mut refs = Refs::default();
        for &u in &units {
            coefficients(&mut w, u, chroma, &mut refs);
        }
        let data = w.finish().unwrap();
        let mut rd = SymbolReader::new(&data, true);
        let mut refs = Refs::default();
        for &u in &units {
            let wiener = matches!(u, Unit::Wiener(_));
            assert_eq!(
                read_unit(&mut rd, wiener, chroma, &mut refs),
                u,
                "case {case}"
            );
        }
    }
}

#[test]
fn unit_symbols_follow_the_frame_type() {
    let wiener = Unit::Wiener([[0; 3]; 2]);
    let sgr = Unit::Sgr {
        set: 3,
        xqd: [0, 0],
    };
    assert_eq!(unit_symbol(kind::WIENER, wiener), 1);
    assert_eq!(unit_symbol(kind::WIENER, Unit::None), 0);
    assert_eq!(unit_symbol(kind::SGRPROJ, sgr), 1);
    assert_eq!(unit_symbol(kind::SWITCHABLE, Unit::None), 0);
    assert_eq!(unit_symbol(kind::SWITCHABLE, wiener), 1);
    assert_eq!(unit_symbol(kind::SWITCHABLE, sgr), 2);
}
