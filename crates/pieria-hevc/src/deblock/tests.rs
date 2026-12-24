//! The deblocking filter's thresholds, strengths and sample filters against 8.7.2.

use pieria_core::Limits;
use pieria_headers::hevc::{parse_picture, parse_sequence};

use super::*;
use crate::craft::{Config, parameter_sets};

#[test]
fn thresholds_follow_table_8_12() {
    assert_eq!(
        [beta(15), beta(16), beta(28), beta(29), beta(51)],
        [0, 6, 18, 20, 64]
    );
    assert_eq!(
        [TC[17], TC[18], TC[26], TC[27], TC[42], TC[47], TC[53]],
        [0, 1, 1, 2, 7, 13, 24]
    );
    // The table never falls.
    assert!(TC.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn motion_decides_the_strength_of_inter_edges() {
    let m = |r0: Option<u8>, r1: Option<u8>, v0: [i16; 2], v1: [i16; 2]| ([r0, r1], [v0, v1]);
    let z = [0, 0];
    // One vector each to the same picture, under a sample apart: no filtering.
    assert!(!motion_differs(
        m(Some(1), None, [4, 4], z),
        m(Some(1), None, [7, 1], z)
    ));
    // A whole sample apart, either way.
    assert!(motion_differs(
        m(Some(1), None, [4, 4], z),
        m(Some(1), None, [8, 4], z)
    ));
    assert!(motion_differs(
        m(Some(1), None, [4, 4], z),
        m(Some(1), None, [4, 0], z)
    ));
    // The same picture through the other list is the same picture (note 1).
    assert!(!motion_differs(
        m(Some(1), None, [4, 4], z),
        m(None, Some(1), z, [5, 5])
    ));
    // Another picture, or another number of vectors.
    assert!(motion_differs(
        m(Some(1), None, z, z),
        m(Some(2), None, z, z)
    ));
    assert!(motion_differs(
        m(Some(1), None, z, z),
        m(Some(1), Some(1), z, z)
    ));
    // Two pictures each, the same two in either order: vectors compared picture by picture.
    assert!(!motion_differs(
        m(Some(1), Some(2), [4, 0], [40, 0]),
        m(Some(2), Some(1), [41, 0], [5, 0])
    ));
    assert!(motion_differs(
        m(Some(1), Some(2), [4, 0], [40, 0]),
        m(Some(2), Some(1), [5, 0], [41, 0])
    ));
    assert!(motion_differs(
        m(Some(1), Some(2), z, z),
        m(Some(1), Some(3), z, z)
    ));
    // The same picture twice each: filtered only if neither pairing of the vectors is close.
    let twice = |v0, v1| m(Some(1), Some(1), v0, v1);
    assert!(!motion_differs(
        twice([0, 0], [40, 0]),
        twice([40, 0], [0, 0])
    ));
    assert!(!motion_differs(
        twice([0, 0], [40, 0]),
        twice([1, 1], [41, 1])
    ));
    assert!(motion_differs(
        twice([0, 0], [40, 0]),
        twice([0, 0], [0, 0])
    ));
    // Intra or lost blocks have no motion: two of them alike, one against a vector not.
    assert!(!motion_differs(m(None, None, z, z), m(None, None, z, z)));
    assert!(motion_differs(m(None, None, z, z), m(Some(0), None, z, z)));
}

/// A plane of two flat halves, `p` left of column 8 and `q` from it on.
fn halves(p: u16, q: u16) -> Plane {
    let mut plane = Plane::new(16, 4, p, &Limits::default()).unwrap();
    for y in 0..4 {
        for x in 8..16 {
            plane.set(x, y, q);
        }
    }
    plane
}

/// The first line of an edge, at its first sample on the Q side.
struct Across {
    x: usize,
    y: usize,
    edge: Edge,
}

/// Filters the four lines of a luma edge from `at` on, and says how.
fn luma_segment(
    plane: &mut Plane,
    at: Across,
    beta: i16,
    tc: i16,
    keep: [bool; 2],
    most: i16,
) -> Option<bool> {
    let rules = Rules {
        beta: [beta, 0],
        tc: [tc, 0],
        keep: [keep, [false; 2]],
        most,
    };
    let to = Place {
        at: plane.at(at.x, at.y),
        stride: plane.width,
        edge: at.edge,
    };
    let [done, none] = of_either!(&mut plane.samples, d => edge::luma(d, to, &rules));
    assert_eq!(none, None);
    done
}

const EDGE: Across = Across {
    x: 8,
    y: 0,
    edge: Edge::Vertical,
};

#[test]
fn a_small_step_between_flat_blocks_is_filtered_strongly() {
    // β 16 and tC 2: flat sides pass every test, and the jump of 4 is under (5 * 2 + 1) >> 1.
    let mut plane = halves(100, 104);
    assert_eq!(
        luma_segment(&mut plane, EDGE, 16, 2, [false; 2], 255),
        Some(true)
    );
    // 8-389 to 8-394 on p = 100, q = 104: a ramp across the three samples each side.
    let line: Vec<u16> = (4..12).map(|x| plane.get(x, 2)).collect();
    assert_eq!(line, [100, 101, 101, 102, 103, 103, 104, 104]);
    // A side kept as it is (PCM or lossless) stays.
    let mut plane = halves(100, 104);
    luma_segment(&mut plane, EDGE, 16, 2, [true, false], 255);
    let line: Vec<u16> = (4..12).map(|x| plane.get(x, 0)).collect();
    assert_eq!(line, [100, 100, 100, 100, 103, 103, 104, 104]);
}

#[test]
fn a_larger_step_gets_the_normal_filter_or_none() {
    // A jump of 8 at tC 2 is too large for the strong filter (8 ≥ 5) and gets the normal one:
    // Δ = (9 * 8 − 3 * 8 + 8) >> 4 = 3, clipped to 2; then p1 and q1 by half of tC.
    let mut plane = halves(100, 108);
    assert_eq!(
        luma_segment(&mut plane, EDGE, 16, 2, [false; 2], 255),
        Some(false)
    );
    let line: Vec<u16> = (5..11).map(|x| plane.get(x, 1)).collect();
    assert_eq!(line, [100, 101, 102, 106, 107, 108]);
    // A Δ of 10 times tC or more is a real edge, left alone: (9 * 60 − 3 * 60 + 8) >> 4 = 23.
    let mut plane = halves(100, 160);
    assert_eq!(
        luma_segment(&mut plane, EDGE, 16, 2, [false; 2], 255),
        Some(false)
    );
    assert_eq!((plane.get(7, 0), plane.get(8, 0)), (100, 160));
    // Sides that aren't flat (d ≥ β) aren't looked at further.
    let mut plane = halves(100, 104);
    for y in 0..4 {
        plane.set(6, y, 130);
    }
    assert_eq!(luma_segment(&mut plane, EDGE, 16, 2, [false; 2], 255), None);
}

#[test]
fn horizontal_edges_filter_down_the_columns() {
    let mut plane = Plane::new(4, 16, 60, &Limits::default()).unwrap();
    for y in 8..16 {
        for x in 0..4 {
            plane.set(x, y, 64);
        }
    }
    let edge = Across {
        x: 0,
        y: 8,
        edge: Edge::Horizontal,
    };
    assert_eq!(
        luma_segment(&mut plane, edge, 16, 2, [false; 2], 255),
        Some(true)
    );
    let column: Vec<u16> = (4..12).map(|y| plane.get(3, y)).collect();
    assert_eq!(column, [60, 61, 61, 62, 63, 63, 64, 64]);
}

#[test]
fn the_slice_of_q0_gives_an_edges_offsets() {
    // Two 16x16 coding tree blocks, each a slice: 8-348, 8-350 and 8-383 take the offsets of
    // the slice holding q0,0, the block right of the edge, for luma and for chroma.
    let limits = Limits::default();
    let sets = parameter_sets(&Config {
        size: [32, 16],
        ..Config::default()
    });
    let sps = parse_sequence(&sets[1], &limits).unwrap();
    let pps = parse_picture(&sets[2], &sps).unwrap();
    assert_eq!(pps.pps_cb_qp_offset, 2);
    let lay = Layout::new(&sps, &pps, &limits).unwrap();
    let filtered = |tc_offsets: [i32; 2]| {
        let mut pic = Current::new(&lay, 8, &limits).unwrap();
        pic.ctb_slice = vec![0, 1];
        pic.slices = tc_offsets
            .map(|tc_offset| SliceInfo {
                tc_offset,
                ..SliceInfo::default()
            })
            .to_vec();
        for y in 0..4 {
            for x in 0..8 {
                let cell = pic.cells.at(x, y).unwrap();
                (cell.flags, cell.qp) = (Cell::INTRA, 30);
                if x == 4 {
                    cell.edges = Cell::LEFT | Cell::LEFT_TRANSFORM;
                }
            }
        }
        for y in 0..8 {
            for x in 0..16 {
                pic.planes[1].set(x, y, if x < 8 { 100 } else { 120 });
                pic.planes[0].set(x, y, 100);
                pic.planes[0].set(x + 16, y, 108);
            }
        }
        Deblock {
            lay: &lay,
            pps: &pps,
            tools: &mut Tools::default(),
        }
        .run(&mut pic);
        let [luma, cb, _] = &pic.planes;
        [luma.get(15, 1), luma.get(16, 1), cb.get(7, 1), cb.get(8, 1)]
    };
    // Luma: Q = 30 + 2 + 2 * 3 = 38, tC 5, a jump of 8 under (5 * 5 + 1) >> 1: the strong
    // filter's ramp. Chroma: QpC(30 + 2) = 31, Q = 31 + 2 + 2 * 3 = 39, tC 5, Δ 8 clipped to 5.
    assert_eq!(filtered([-3, 3]), [103, 105, 105, 115]);
    // The other way round, Q = 26 and 27: tC 1 and 2.
    assert_eq!(filtered([3, -3]), [101, 107, 102, 118]);
}
