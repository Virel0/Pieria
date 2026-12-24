use super::*;
use crate::consts::{block, block_height, block_width};
use crate::craft::test_frame;

#[test]
fn a_transform_block_comes_back_as_it_was_written() {
    let mut tape = Tape::default();
    // The last of each: plane, place, size, type and number of coefficients.
    tape.transform(2, [31, 31], 18);
    tape.coefs(15, 1024);
    let (least, most) = (-(1 << 19), (1 << 19) - 1);
    for i in 0..1024 {
        tape.coef(1023 - i, if i % 2 == 0 { least } else { most });
    }
    tape.transform(0, [3, 0], 0);
    let mut reel = tape.reel();
    let (first, coefs) = reel.transform().unwrap();
    let expected = Transformed {
        plane: 2,
        at4: [31, 31],
        tx: 18,
        tx_type: 15,
        coefs: 1024,
    };
    assert_eq!(first, expected);
    for (i, &word) in coefs.iter().enumerate() {
        let value = if i % 2 == 0 { least } else { most };
        assert_eq!((word & 1023, word as i32 >> 10), (1023 - i as u32, value));
    }
    let (second, coefs) = reel.transform().unwrap();
    assert_eq!((second.plane, second.at4, second.tx), (0, [3, 0], 0));
    assert!(coefs.is_empty() && reel.transform().is_none());
}

#[test]
fn a_reel_gives_a_superblocks_blocks_and_stops() {
    test_frame(|f| {
        let mut tape = Tape::default();
        // The last block of a superblock, the first of the next, and one of the row below.
        for (row, col) in [(15, 15), (0, 16), (16, 0)] {
            tape.block(&Block::plain(f, row, col, block::B4X4), None);
        }
        let mut reel = tape.reel();
        for (row, col, place) in [(0, 0, (15, 15)), (0, 16, (0, 16)), (16, 0, (16, 0))] {
            let b = reel.block(row, col, 16).unwrap();
            assert_eq!((b.row(), b.col()), place);
            assert!(reel.block(row, col, 16).is_none());
        }
    });
}

#[test]
fn a_colour_map_has_the_size_that_was_read() {
    test_frame(|f| {
        for size in 0..block::INVALID {
            let mut tape = Tape::default();
            tape.block(&Block::plain(f, 0, 0, size), None);
            let b = *tape.reel().block(0, 0, 32).unwrap();
            // `blockWidth` and `blockHeight` of `palette_tokens( )`.
            let luma = [block_width(size), block_height(size)];
            let chroma = luma.map(|n| if n >> 1 < 4 { (n >> 1) + 2 } else { n >> 1 });
            assert_eq!(b.map_sizes([1, 1]), [luma, chroma], "size {size}");
        }
    });
}
