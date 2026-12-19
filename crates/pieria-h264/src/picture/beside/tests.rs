use pieria_core::Limits;

use crate::layer::Here;
use crate::picture::{Current, Kind, Layout, Pairs, Raster};

/// A picture of 3 by 4 macroblocks, the first `first` of them decoded in slice 1 and the rest
/// in slice 2; as an MBAFF frame where `fields` is given, the pairs whose top macroblocks'
/// grid indices are in it field pairs.
fn picture(first: usize, fields: Option<&[usize]>) -> Current {
    let mut pic = Current::new(3, 4, &Limits::default()).unwrap();
    pic.mbaff = fields.is_some();
    for (g, m) in pic.mbs.iter_mut().enumerate() {
        // An MBAFF frame's slices hold whole pairs: both macroblocks of a pair in one slice.
        let order = if fields.is_some() {
            (g / 3) / 2 * 3 + g % 3
        } else {
            g
        };
        m.slice = if order < first { 1 } else { 2 };
        m.kind = Kind::Inter;
        let top = (g / 3) / 2 * 6 + g % 3;
        m.field = fields.is_some_and(|f| f.contains(&top));
    }
    pic
}

/// Where macroblock `mb` of `pic` is.
fn here(pic: &Current, mb: usize) -> Here {
    Here {
        mb,
        slice: pic.mbs[mb].slice,
        intra: false,
        first: (4 * (mb % pic.mbs_x), 4 * (mb / pic.mbs_x)),
    }
}

/// Checks every block beside every macroblock of `pic` against the search from its location
/// ([`Current::block`], [`Current::chroma_block`]), each asked with nothing kept from the
/// other; gives how many were there.
fn agree<L: Layout>(pic: &Current) -> usize {
    let mut there = 0;
    for mb in 0..pic.mbs.len() {
        let at = here(pic, mb);
        let (x, y) = (at.first.0 as isize, at.first.1 as isize);
        let fresh = |found: Option<usize>| {
            pic.seen.forget();
            found
        };
        for k in 0..4 {
            let i = k as isize;
            let left = fresh(pic.left_of::<L>(at, k));
            let searched = fresh(
                pic.block::<L>(x - 1, y + i, mb, 0, at.slice)
                    .map(|(_, i)| i),
            );
            assert_eq!(left, searched, "left of row {k} of {mb}");
            let above = fresh(pic.above::<L>(at, k));
            let searched = fresh(
                pic.block::<L>(x + i, y - 1, mb, 0, at.slice)
                    .map(|(_, i)| i),
            );
            assert_eq!(above, searched, "above column {k} of {mb}");
            there += usize::from(left.is_some()) + usize::from(above.is_some());
            // The same blocks with their macroblocks and places in the grid.
            let block = pic.left_block::<L>(at, k);
            pic.seen.forget();
            let searched = pic.block_at::<L>(x - 1, y + i, mb, 0, at.slice);
            pic.seen.forget();
            assert_eq!(block, searched, "the block left of row {k} of {mb}");
            let block = pic.above_block::<L>(at, k);
            pic.seen.forget();
            let searched = pic.block_at::<L>(x + i, y - 1, mb, 0, at.slice);
            pic.seen.forget();
            assert_eq!(block, searched, "the block above column {k} of {mb}");
        }
        let (x, y) = (x / 2, y / 2);
        for k in 0..2 {
            let i = k as isize;
            let left = fresh(pic.chroma_left_of::<L>(at, k));
            let searched = fresh(
                pic.chroma_block::<L>(x - 1, y + i, mb, at.slice)
                    .map(|(_, i)| i),
            );
            assert_eq!(left, searched, "chroma left of {k} of {mb}");
            let above = fresh(pic.chroma_above::<L>(at, k));
            let searched = fresh(
                pic.chroma_block::<L>(x + i, y - 1, mb, at.slice)
                    .map(|(_, i)| i),
            );
            assert_eq!(above, searched, "chroma above {k} of {mb}");
            there += usize::from(left.is_some()) + usize::from(above.is_some());
        }
    }
    there
}

#[test]
fn blocks_beside_a_macroblock_in_raster_order_are_the_ones_a_search_finds() {
    // One slice: every macroblock but the first column's has blocks to its left, every one
    // but the first row's above, each with four luma blocks and two chroma blocks on that side.
    assert_eq!(agree::<Raster>(&picture(12, None)), (8 + 9) * 6);
    // A slice ending inside a row and at a row's end.
    for first in [1, 4, 6, 11] {
        let pic = picture(first, None);
        assert!(agree::<Raster>(&pic) < (8 + 9) * 6, "slice 1 of {first}");
    }
    // Macroblock 4 is at (1, 1): left of its row 2 is block (3, 6) of the grid, above its
    // column 3 block (7, 3); in a chroma grid, (1, 3) and (3, 1).
    let pic = picture(12, None);
    let at = here(&pic, 4);
    assert_eq!(pic.left_of::<Raster>(at, 2), Some(6 * 12 + 3));
    assert_eq!(pic.above::<Raster>(at, 3), Some(3 * 12 + 7));
    assert_eq!(pic.chroma_left_of::<Raster>(at, 1), Some(3 * 6 + 1));
    assert_eq!(pic.chroma_above::<Raster>(at, 1), Some(6 + 3));
    // The slice before isn't beside it.
    let pic = picture(4, None);
    let at = here(&pic, 4);
    assert_eq!(pic.left_of::<Raster>(at, 0), None);
    assert_eq!(pic.above::<Raster>(at, 0), None);
    assert_eq!(pic.left_of::<Raster>(here(&pic, 5), 0), Some(4 * 12 + 7));
}

#[test]
fn blocks_beside_a_macroblock_of_a_pair_are_the_ones_a_search_finds() {
    // Pairs of every kind beside pairs of every kind: the 64 ways six pairs can be field or
    // frame pairs, in one slice and with a slice ending after each pair.
    let tops = [0, 1, 2, 6, 7, 8];
    for kinds in 0..64 {
        let fields: Vec<usize> = (0..6)
            .filter(|b| kinds >> b & 1 == 1)
            .map(|b| tops[b])
            .collect();
        for first in 0..=6 {
            let pic = picture(first, Some(&fields));
            let there = agree::<Pairs>(&pic);
            assert!(
                there > 0 || first == 0,
                "pairs {kinds:#b}, slice 1 of {first}"
            );
        }
    }
    // A frame macroblock next to a field pair: the first lines of its rows of blocks are
    // even lines of the pair, so all four are the top field macroblock's, two rows of the
    // frame macroblock to each of its rows.
    let pic = picture(6, Some(&[6]));
    let at = here(&pic, 7);
    assert_eq!(pic.left_of::<Pairs>(at, 0), Some(8 * 12 + 3));
    assert_eq!(pic.left_of::<Pairs>(at, 1), Some(8 * 12 + 3));
    assert_eq!(pic.left_of::<Pairs>(at, 2), Some(9 * 12 + 3));
    assert_eq!(pic.left_of::<Pairs>(at, 3), Some(9 * 12 + 3));
}

#[test]
fn an_answer_kept_for_a_pair_serves_both_ways_of_asking() {
    let pic = picture(6, Some(&[6]));
    let at = here(&pic, 10);
    pic.seen.forget();
    let searched = pic.block::<Pairs>(3, 13, 10, 0, 1).map(|(_, i)| i);
    assert_eq!(pic.left_of::<Pairs>(at, 1), searched);
    pic.seen.forget();
    let beside = pic.chroma_above::<Pairs>(at, 1);
    assert_eq!(
        pic.chroma_block::<Pairs>(3, 5, 10, 1).map(|(_, i)| i),
        beside
    );
}

#[test]
fn a_block_of_the_macroblock_itself_is_there_once_decoded() {
    use crate::picture::within;
    use crate::tables::BLOCK_INDEX;
    // The macroblock whose first block is (4, 8): its sixteen blocks, each against every
    // block that could be asking.
    let first = (4, 8);
    for (i, &index) in BLOCK_INDEX.iter().enumerate() {
        let (x, y) = (4 + (i % 4) as isize, 8 + (i / 4) as isize);
        for before in 0..=16u8 {
            assert_eq!(within(first, x, y, before), Some(index < before), "{i}");
        }
    }
    // Block 3, at (1, 1) of the macroblock, sees block 1 above it and block 2 left of it, but
    // not block 6 right of it, which comes after.
    assert_eq!(within(first, 5, 8, 3), Some(true));
    assert_eq!(within(first, 4, 9, 3), Some(true));
    assert_eq!(within(first, 6, 9, 3), Some(false));
    // Outside the macroblock on each side, and before the picture's first block: to be
    // searched for.
    for (x, y) in [
        (3, 8),
        (8, 8),
        (4, 7),
        (4, 12),
        (3, 7),
        (8, 7),
        (-1, 8),
        (4, -1),
    ] {
        assert_eq!(within(first, x, y, 16), None, "({x}, {y})");
    }
    assert_eq!(within((0, 0), -1, 0, 16), None);
}
