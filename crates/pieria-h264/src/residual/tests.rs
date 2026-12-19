use super::*;
use crate::picture::block_xy;

#[test]
fn a_macroblocks_place_gives_each_blocks_place_in_the_grids() {
    // Every block of macroblocks in pictures of several widths: the luma block's index as
    // `block_xy` gives its column and row, and the chroma block's as its column and row in a
    // grid of two blocks a macroblock.
    for mbs_x in [1usize, 2, 11, 120] {
        for mb in [
            0,
            1,
            mbs_x - 1,
            mbs_x,
            3 * mbs_x + mbs_x / 2,
            67 * mbs_x + mbs_x - 1,
        ] {
            let at = Place::among(mbs_x, mb);
            assert_eq!((at.w4, at.w2), (4 * mbs_x, 2 * mbs_x));
            for (blk, &(bx, by)) in BLOCK_XY.iter().enumerate() {
                let (x, y) = block_xy(mbs_x, mb, blk);
                let index = at.luma + usize::from(by) * at.w4 + usize::from(bx);
                assert_eq!(
                    index,
                    y * at.w4 + x,
                    "{mbs_x} wide, macroblock {mb}, block {blk}"
                );
            }
            for blk in 0..4 {
                let (x, y) = ((mb % mbs_x) * 2 + blk % 2, (mb / mbs_x) * 2 + blk / 2);
                let index = at.chroma + (blk / 2) * at.w2 + blk % 2;
                assert_eq!(
                    index,
                    y * at.w2 + x,
                    "{mbs_x} wide, macroblock {mb}, block {blk}"
                );
            }
        }
    }
}
