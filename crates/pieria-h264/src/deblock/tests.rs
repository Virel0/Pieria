use super::*;
use pieria_core::Limits;

#[test]
fn an_edge_between_macroblocks_of_one_qp_and_different_chroma_offsets_takes_their_average() {
    // Four macroblocks of QP 36, the last decoded with a picture parameter set whose Cb
    // offset is -12, as a slice of its own may have: its QPc for Cb is 24 (table 8-15) where
    // its neighbours' is 34, so its left and top edges filter Cb at their average, 29: α 22,
    // and tC0 1 at bS 2. Cr, with no offset, has QPc 34 on both sides: α 40, tC0 2.
    let mut pic = Current::new(2, 2, &Limits::default()).unwrap();
    for (i, m) in pic.mbs.iter_mut().enumerate() {
        m.slice = 1;
        m.kind = Kind::Inter;
        m.qp = 36;
        // Coefficients in the blocks along the last one's left and top edges: bS 2 there.
        m.nonzero = [0, 0xF000, 0x8888, 0][i];
    }
    pic.mbs[3].chroma_offsets = [-12, 0];
    // A step of 15 into the last macroblock: below α at QPc 29 and 34, not at 24 (α 12).
    for plane in [&mut pic.planes.cb, &mut pic.planes.cr] {
        for (i, s) in plane.iter_mut().enumerate() {
            *s = if i % 16 >= 8 && i / 16 >= 8 { 115 } else { 100 };
        }
    }
    rows(&mut pic, 0..2);
    // Δ = (4 * 15 + 4) >> 3 = 8, clipped to tC = tC0 + 1: 2 for Cb, 3 for Cr. The corner sample
    // was moved by the left edge before the top edge took it: Δ = (4 * (q0 - 100) + (100 - q0)
    // + 4) >> 3 = 5 for both, clipped likewise.
    for (plane, tc) in [(&pic.planes.cb, 2), (&pic.planes.cr, 3)] {
        for (i, &s) in plane.iter().enumerate() {
            let (x, y) = (i % 16, i / 16);
            let want = match (x, y) {
                (8, 8) => 115 - 2 * tc,
                (7, 8..) | (8.., 7) => 100 + tc,
                (8, 9..) | (9.., 8) => 115 - tc,
                (8.., 8..) => 115,
                _ => 100,
            };
            assert_eq!(s, want, "({x}, {y})");
        }
    }
    assert!(pic.planes.y.iter().all(|&s| s == 0));
}

#[test]
fn each_macroblock_is_filtered_with_the_offsets_of_its_own_slice() {
    // Two macroblocks of QP 36 side by side, every block coded (bS 2 on every edge), the
    // second in a slice whose two offsets are -6 (held doubled): indexA and indexB are 36 for
    // the first (α 50, β 11, tC0 3) and 24 for the second (α 12, β 4, tC0 1).
    let mut pic = Current::new(2, 1, &Limits::default()).unwrap();
    for m in pic.mbs.iter_mut() {
        m.slice = 1;
        m.kind = Kind::Inter;
        m.qp = 36;
        m.nonzero = 0xFFFF;
    }
    pic.mbs[1].slice = 2;
    pic.mbs[1].filter = (0, -12, -12);
    // A step of 8 down the middle of each macroblock, the same on every row.
    for (i, s) in pic.planes.y.iter_mut().enumerate() {
        *s = if i % 16 >= 8 { 108 } else { 100 };
    }
    rows(&mut pic, 0..1);
    // Across each step Δ = (4 * 8 - 8 + 4) >> 3 = 3, within tC = tC0 + 2 for both, so p0 and
    // q0 become 103 and 105; p1 and q1 move by (100 + 104 - 200) >> 1 = 2 clipped to tC0: by 2
    // in the first macroblock and by 1 in the second.
    for row in pic.planes.y.chunks(32).take(16) {
        assert_eq!(row[6..10], [102, 103, 105, 106], "{row:?}");
        assert_eq!(row[22..26], [101, 103, 105, 107], "{row:?}");
    }
}
