use pieria_core::Limits;

use super::*;
use crate::picture::{Kind, Raster};

/// A picture of 2 by 2 macroblocks in slice 1, the first three decoded: an intra one, another
/// intra one, and an inter one (left of the fourth). The block above the fourth macroblock's
/// first has mode 7 and the block left of it mode 5.
fn picture() -> Current {
    let mut pic = Current::new(2, 2, &Limits::default()).unwrap();
    for (m, kind) in pic
        .mbs
        .iter_mut()
        .zip([Kind::I4x4, Kind::I4x4, Kind::Inter])
    {
        m.slice = 1;
        m.kind = kind;
    }
    pic.mbs[3].slice = 1;
    pic.mbs[3].kind = Kind::I4x4;
    let w4 = pic.w4();
    pic.modes[3 * w4 + 4] = 7;
    pic.modes[4 * w4 + 3] = 5;
    pic
}

/// Where the fourth macroblock is.
fn fourth() -> Here {
    Here {
        mb: 3,
        slice: 1,
        intra: true,
        first: (4, 4),
    }
}

#[test]
fn a_block_takes_the_lesser_mode_of_the_blocks_left_and_above() {
    let mut pic = picture();
    let at = fourth();
    // The first block, from the macroblocks left and above.
    assert_eq!(predicted_mode::<Raster>(false, &pic, at, (4, 4), 0), 5);
    // Its own first block decoded with mode 3: the second takes the lesser of that and the
    // mode above it, 2 where nothing was set.
    let w4 = pic.w4();
    pic.modes[4 * w4 + 4] = 3;
    assert_eq!(predicted_mode::<Raster>(false, &pic, at, (5, 4), 1), 2);
    pic.modes[3 * w4 + 5] = 8;
    assert_eq!(predicted_mode::<Raster>(false, &pic, at, (5, 4), 1), 3);
    // The third, below the first and beside the macroblock to the left.
    pic.modes[5 * w4 + 3] = 1;
    assert_eq!(predicted_mode::<Raster>(false, &pic, at, (4, 5), 2), 1);
}

#[test]
fn an_inter_neighbour_gives_dc_under_constrained_intra_prediction() {
    let mut pic = picture();
    let at = fourth();
    // The macroblock to the left is inter: its block is as good as not there.
    assert_eq!(predicted_mode::<Raster>(true, &pic, at, (4, 4), 0), 2);
    // A block of the macroblock itself is intra whatever is beside the macroblock.
    let w4 = pic.w4();
    pic.modes[4 * w4 + 4] = 3;
    pic.modes[3 * w4 + 5] = 8;
    assert_eq!(predicted_mode::<Raster>(true, &pic, at, (5, 4), 1), 3);
    // Intra, it counts again.
    pic.mbs[2].kind = Kind::I16x16;
    assert_eq!(predicted_mode::<Raster>(true, &pic, at, (4, 4), 0), 5);
}

#[test]
fn a_block_with_no_neighbour_in_its_slice_takes_dc() {
    let mut pic = picture();
    let at = fourth();
    pic.mbs[2].slice = 2;
    assert_eq!(predicted_mode::<Raster>(false, &pic, at, (4, 4), 0), 2);
    pic.mbs[2].slice = 1;
    pic.mbs[1].slice = 2;
    assert_eq!(predicted_mode::<Raster>(false, &pic, at, (4, 4), 0), 2);
    // The picture's first macroblock has nothing beside it.
    let first = Here {
        mb: 0,
        slice: 1,
        intra: true,
        first: (0, 0),
    };
    assert_eq!(predicted_mode::<Raster>(false, &pic, first, (0, 0), 0), 2);
}
