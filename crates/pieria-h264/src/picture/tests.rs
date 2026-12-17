use super::*;

/// A picture of 3 by 2 macroblocks whose first `decoded` were decoded in slice 1.
fn picture(decoded: usize) -> Current {
    let mut pic = Current::new(3, 2, &Limits::default()).unwrap();
    for m in pic.mbs.iter_mut().take(decoded) {
        m.slice = 1;
        m.kind = Kind::I4x4;
    }
    pic
}

#[test]
fn blocks_of_the_current_macroblock_are_there_once_decoded() {
    let pic = picture(4);
    // Macroblock 4 is at (1, 1); its block 3 is at (5, 5) of the grid.
    assert_eq!(pic.block::<Raster>(4, 4, 4, 3, 1), Some((4, 4 * 12 + 4)));
    // Block 4, (6, 4), comes after block 3: not yet decoded.
    assert_eq!(pic.block::<Raster>(6, 4, 4, 3, 1), None);
    // Above and right of macroblock 4 is macroblock 2, decoded in the slice.
    assert_eq!(
        pic.block::<Raster>(8, 3, 4, 0, 1).map(|(mb, _)| mb),
        Some(2)
    );
    // Right of it, macroblock 5 isn't decoded; outside the picture nothing is.
    assert_eq!(pic.block::<Raster>(8, 4, 4, 0, 1), None);
    assert_eq!(pic.block::<Raster>(-1, 4, 3, 0, 1), None);
    assert_eq!(pic.block::<Raster>(12, 0, 2, 0, 1), None);
}

#[test]
fn other_slices_are_not_neighbours() {
    let mut pic = picture(4);
    pic.mbs[0].slice = 2;
    assert_eq!(pic.neighbour::<Raster>(1, false, 1), None);
    assert_eq!(pic.neighbour::<Raster>(3, true, 1), None);
    assert_eq!(pic.neighbour::<Raster>(4, true, 1), Some(1));
    assert_eq!(pic.neighbour::<Raster>(3, false, 1), None);
    assert_eq!(pic.chroma_block::<Raster>(1, 1, 0, 2), Some((0, 7)));
    assert_eq!(pic.chroma_block::<Raster>(2, 0, 4, 1), Some((1, 2)));
}

#[test]
fn grids_are_held_within_the_limits() {
    let limits = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    assert!(Current::new(3, 2, &limits).is_err());
    assert!(Planes::new(3, 2, 128, &Limits::default()).is_ok_and(|p| p.y.len() == 48 * 32));
}

#[test]
fn a_window_holds_the_rows_between_those_let_go_and_those_covered() {
    // 1 macroblock wide, 20 rows: a luma row is 256 samples, a chroma row 64.
    let mut planes = Planes::new(1, 20, 7, &Limits::default()).unwrap();
    planes.window(1, 20);
    assert!(
        planes.y.is_empty() && planes.y.capacity() == 0,
        "no room kept for all"
    );
    planes.cover(3);
    assert_eq!((planes.y.len(), planes.cb.len()), (3 * 256, 3 * 64));
    // Each row marked with its number.
    planes.cover(12);
    for (r, row) in planes.y.chunks_mut(256).enumerate() {
        row.fill(r as u8);
    }
    for (r, row) in planes.cb.chunks_mut(64).enumerate() {
        row.fill(r as u8);
    }
    // Fewer than 8 rows let go stay held.
    planes.let_go(7);
    assert_eq!((planes.first, planes.base(16, 16)), (0, 0));
    planes.let_go(9);
    assert_eq!(planes.first, 9);
    assert_eq!(planes.base(16, 16), 9 * 256);
    assert_eq!(planes.base(8, 8), 9 * 64);
    // Rows 9 to 11 moved to the start, the room kept.
    assert!(planes.y[..256].iter().all(|&s| s == 9));
    assert!(planes.y[2 * 256..3 * 256].iter().all(|&s| s == 11));
    assert!(planes.cb[64..128].iter().all(|&s| s == 10));
    assert_eq!(planes.y.len(), 12 * 256);
    // Covering goes on from there, growing only past the room, and never past the picture.
    planes.cover(21);
    assert_eq!(planes.y.len(), 12 * 256);
    planes.cover(30);
    assert_eq!(planes.y.len(), 12 * 256, "11 rows from row 9 fit");
    assert_eq!(held(9 * 256 + 5, planes.base(16, 16)), 5);
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "let go of before it was finished")]
fn reaching_above_the_window_stops_a_debug_build() {
    // A row let go of too early would otherwise be skipped quietly, its pixels wrong.
    let mut planes = Planes::new(1, 20, 7, &Limits::default()).unwrap();
    planes.window(1, 20);
    planes.cover(12);
    planes.let_go(9);
    let _ = held(5, planes.base(16, 16));
}
