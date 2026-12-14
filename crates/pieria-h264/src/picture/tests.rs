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
