use pieria_core::Limits;

use super::*;

fn plane(w: usize, h: usize, sample: impl Fn(usize, usize) -> u16) -> Plane {
    let mut plane = Plane::new(w, h, 0, &Limits::default()).unwrap();
    for y in 0..h {
        for x in 0..w {
            plane.set(x, y, sample(x, y));
        }
    }
    plane
}

fn source<'a>(cdef: &'a Plane, deblocked: &'a Plane, stripe: [i32; 2]) -> Source<'a> {
    Source {
        cdef,
        deblocked,
        end_x: cdef.width as i32 - 1,
        end_y: cdef.height as i32 - 1,
        stripe_start: stripe[0],
        stripe_end: stripe[1],
    }
}

#[test]
fn units_are_counted_to_the_nearest_whole_one() {
    assert_eq!(count_units(64, 20), 1);
    assert_eq!(count_units(64, 95), 1);
    assert_eq!(count_units(64, 96), 2);
    assert_eq!(count_units(64, 100), 2);
    assert_eq!(count_units(256, 1920), 8);
}

#[test]
fn samples_past_a_stripe_come_from_before_cdef_and_no_further_than_two_rows() {
    let cdef = plane(8, 16, |_, y| y as u16);
    let deblocked = plane(8, 16, |_, y| 100 + y as u16);
    let src = source(&cdef, &deblocked, [4, 11]);
    assert_eq!(src.get(0, 4), 4);
    assert_eq!(src.get(0, 11), 11);
    assert_eq!(
        (src.get(0, 3), src.get(0, 2), src.get(0, 1), src.get(0, 0)),
        (103, 102, 102, 102)
    );
    assert_eq!(
        (src.get(0, 12), src.get(0, 13), src.get(0, 14)),
        (112, 113, 113)
    );
    // And none from outside the plane.
    assert_eq!(src.get(-5, 5), src.get(0, 5));
    assert_eq!(src.get(50, 40), src.get(7, 15));
}

#[test]
fn a_wiener_filter_with_no_coefficients_changes_nothing() {
    let cdef = plane(16, 16, |x, y| (x * 13 + y * 29) as u16 % 256);
    let src = source(&cdef, &cdef, [0, 15]);
    let mut out = plane(16, 16, |_, _| 0);
    let unit = LrUnit {
        kind: WIENER,
        ..LrUnit::default()
    };
    let area = Area {
        x: 0,
        y: 0,
        w: 16,
        h: 16,
    };
    wiener(&src, &unit, area, 8, &mut out, &mut Work::default());
    assert_eq!(out, cdef);
}

#[test]
fn a_wiener_filter_averages_along_its_taps() {
    // A step across: the vertical filter passes it, the horizontal one spreads it.
    let cdef = plane(16, 8, |x, _| if x < 8 { 40 } else { 200 });
    let src = source(&cdef, &cdef, [0, 7]);
    let mut out = plane(16, 8, |_, _| 0);
    let unit = LrUnit {
        kind: WIENER,
        wiener: [[0; 3], [0, 0, 16]],
        ..LrUnit::default()
    };
    wiener(
        &src,
        &unit,
        Area {
            x: 0,
            y: 0,
            w: 16,
            h: 8,
        },
        8,
        &mut out,
        &mut Work::default(),
    );
    // Taps 16, 96, 16 of 128: the samples beside the step take an eighth of it.
    assert_eq!(out.row(5, 3, 6), &[40, 40, 60, 180, 200, 200]);
}

#[test]
fn the_self_guided_filter_keeps_a_flat_picture_flat() {
    for (depth, value) in [(8, 100), (10, 700)] {
        let cdef = plane(16, 16, |_, _| value);
        let src = source(&cdef, &cdef, [0, 15]);
        for set in [0, 5, 11, 14] {
            let mut out = plane(16, 16, |_, _| 0);
            let unit = LrUnit {
                kind: SGRPROJ,
                sgr_set: set,
                sgr_xqd: [10, 80],
                ..LrUnit::default()
            };
            let area = Area {
                x: 0,
                y: 0,
                w: 16,
                h: 16,
            };
            self_guided(&src, &unit, area, depth, &mut out, &mut Work::default());
            assert_eq!(out, cdef, "set {set} at {depth} bits");
        }
    }
}

#[test]
fn the_self_guided_filter_smooths_noise_and_keeps_an_edge() {
    // Noise of two steps on a flat ground is evened out; a step of a hundred stays.
    let noisy = plane(16, 16, |x, y| 100 + 2 * ((x + y) & 1) as u16);
    let src = source(&noisy, &noisy, [0, 15]);
    let mut out = plane(16, 16, |_, _| 0);
    // The set that smooths most, and none of the unfiltered sample (the second weight).
    let unit = LrUnit {
        kind: SGRPROJ,
        sgr_set: 9,
        sgr_xqd: [31, 0],
        ..LrUnit::default()
    };
    let area = Area {
        x: 0,
        y: 0,
        w: 16,
        h: 16,
    };
    self_guided(&src, &unit, area, 8, &mut out, &mut Work::default());
    let spread = |p: &Plane| {
        let row = p.row(4, 8, 8);
        row.iter().max().unwrap() - row.iter().min().unwrap()
    };
    assert_eq!(spread(&noisy), 2);
    assert!(spread(&out) == 0, "{:?}", out.row(4, 8, 8));
    let edge = plane(16, 16, |x, _| if x < 8 { 50 } else { 150 });
    let src = source(&edge, &edge, [0, 15]);
    self_guided(&src, &unit, area, 8, &mut out, &mut Work::default());
    assert!(
        out.get(6, 8) < 60 && out.get(9, 8) > 140,
        "{:?}",
        out.row(4, 8, 8)
    );
}
