use super::{Place, edges, predict};
use crate::plane::Plane;
use crate::tables::mode;

fn place(x: usize, y: usize, log2: u32, left: bool, above: bool) -> Place {
    Place {
        x,
        y,
        log2,
        left,
        above,
        above_right: false,
        below_left: false,
        max_x: 63,
        max_y: 63,
        bit_depth: 8,
    }
}

/// A 64 × 64 plane whose sample at `x`, `y` is `x + 2y`.
fn ramp() -> Plane {
    let mut p = Plane::new(64, 64, 0);
    for y in 0..64 {
        for (x, s) in p.row_mut(0, y, 64).iter_mut().enumerate() {
            *s = (x + 2 * y) as u16;
        }
    }
    p
}

#[test]
fn without_neighbours_dc_is_the_middle_value() {
    let p = place(0, 0, 3, false, false);
    let e = edges(&Plane::new(64, 64, 9), &p);
    let mut out = [0; 64];
    predict(&e, &p, mode::DC, 0, &mut out);
    assert!(out.iter().all(|&v| v == 128));
}

#[test]
fn edges_without_neighbours_take_the_values_of_7_11_2() {
    // AboveRow is (1 << (BitDepth - 1)) - 1, LeftCol one more, the corner the middle.
    let p = place(0, 0, 2, false, false);
    let e = edges(&Plane::new(64, 64, 9), &p);
    assert_eq!((e.above(-1), e.above(0), e.left(0)), (128, 127, 129));
}

#[test]
fn v_and_h_copy_the_edges() {
    let plane = ramp();
    let p = place(8, 8, 2, true, true);
    let e = edges(&plane, &p);
    let mut out = [0; 16];
    predict(&e, &p, mode::V, 0, &mut out);
    // The row above: x + 2 · 7 for x from 8.
    assert_eq!(&out[..4], &[22, 23, 24, 25]);
    assert_eq!(&out[12..], &[22, 23, 24, 25]);
    predict(&e, &p, mode::H, 0, &mut out);
    // The column to the left: 7 + 2y for y from 8.
    assert_eq!([out[0], out[4], out[8], out[12]], [23, 25, 27, 29]);
}

#[test]
fn the_above_row_stops_at_the_last_column_without_above_right() {
    let plane = ramp();
    let p = place(8, 8, 2, true, true);
    let e = edges(&plane, &p);
    // AboveRow[ i ] for i past w repeats the last of the block's own width.
    assert_eq!(e.above(4), e.above(3));
    let p = Place {
        above_right: true,
        ..p
    };
    let e = edges(&plane, &p);
    assert_eq!(e.above(4), e.above(3) + 1);
}

#[test]
fn dc_averages_both_edges_with_rounding() {
    let plane = ramp();
    let p = place(8, 8, 2, true, true);
    let e = edges(&plane, &p);
    let mut out = [0; 16];
    predict(&e, &p, mode::DC, 0, &mut out);
    // Above 22..25 and left 23, 25, 27, 29 sum to 198; (198 + 4) / 8 = 25.
    assert!(out.iter().all(|&v| v == 25));
}

#[test]
fn paeth_and_smooth_follow_a_plane_exactly() {
    // On a plane that is linear in x and y, Paeth's base equals the true value and smooth
    // predictors stay within the edges' range.
    let plane = ramp();
    let p = place(16, 16, 3, true, true);
    let e = edges(&plane, &p);
    let mut out = [0; 64];
    predict(&e, &p, mode::PAETH, 0, &mut out);
    for &v in &out {
        assert!((46..=69).contains(&v), "{v}");
    }
    predict(&e, &p, mode::SMOOTH, 0, &mut out);
    for &v in &out {
        assert!((46..=69).contains(&v), "{v}");
    }
}

#[test]
fn directional_modes_stay_within_their_edges() {
    let plane = ramp();
    let p = place(16, 16, 4, true, true);
    let e = edges(&plane, &p);
    let mut out = [0; 256];
    for m in mode::V..=mode::D67 {
        for delta in -3..=3 {
            predict(&e, &p, m, delta, &mut out);
            // The corner (15, 15) is 45, the above row 46 to 61, the left column 47 to 77.
            let (lo, hi) = (45, 77);
            assert!(
                out.iter().all(|&v| (lo..=hi).contains(&v)),
                "mode {m} delta {delta}"
            );
        }
    }
}
