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
