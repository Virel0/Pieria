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

#[test]
fn levels_come_back_as_they_were_written() {
    let mut tape = Tape::default();
    // The first level of each block: none at place 0, those a word holds, and longer ones.
    let firsts = [
        None,
        Some((1, true)),
        Some((MOST_LEVEL, false)),
        Some((MOST_LEVEL + 1, true)),
        Some((0, false)),
        Some(((1 << 20) - 1, true)),
    ];
    let others = |n: usize| (0..n).map(|i| (1023 - i, 1 + i as u32 % MOST_LEVEL, i % 3 == 0));
    let counts = [1, 2, 700, MOST_LEVELS - 1];
    for first in firsts {
        for n in counts {
            tape.transform(1, [2, 3], 4);
            tape.levels(5, n + usize::from(first.is_some()));
            if let Some((level, negative)) = first {
                tape.first_level(level, negative);
            }
            tape.more_levels(others(n));
            // A block with coefficients, and one with nothing, between those with levels.
            tape.transform(0, [0, 0], 0);
            tape.coefs(0, 1);
            tape.coef(7, -9);
            tape.transform(0, [1, 0], 0);
        }
    }
    let mut reel = tape.reel();
    for first in firsts {
        for n in counts {
            let (block, coefs) = reel.transform().unwrap();
            assert!(coefs.is_empty());
            assert_eq!(
                (block.plane, block.at4, block.tx, block.tx_type),
                (1, [2, 3], 4, 5)
            );
            let levels = reel.levels(&block).unwrap();
            // A short first level comes with the others, at its place.
            let short = first.filter(|(level, _)| (1..=MOST_LEVEL).contains(level));
            assert_eq!(levels.first, first.filter(|_| short.is_none()));
            let short = short.map(|(level, negative)| (0, level, negative));
            assert!(levels.iter().eq(short.into_iter().chain(others(n))));
            let (block, coefs) = reel.transform().unwrap();
            assert_eq!(coefs.len(), 1);
            assert!(reel.levels(&block).is_none());
            let (block, coefs) = reel.transform().unwrap();
            assert!(coefs.is_empty() && reel.levels(&block).is_none());
        }
    }
    assert!(reel.transform().is_none());
}

#[test]
fn a_reel_starts_at_any_row_of_superblocks_that_was_marked() {
    test_frame(|f| {
        let mut tape = Tape::default();
        // Three rows of superblocks, of two, none and one block, each with a transform block
        // whose coefficient is its block's number, and the first with a palette.
        let mut number = 0;
        for (row, blocks) in [2, 0, 1].into_iter().enumerate() {
            for col in 0..blocks {
                number += 1;
                tape.transform(0, [0, 0], 0);
                tape.coefs(0, 1);
                tape.coef(0, number);
                let mut b = Block::plain(f, row * 16, col * 16, block::B4X4);
                b.palette_size = [usize::from(number == 1) * 2, 0];
                b.palette[0][0] = 77;
                tape.block(&b, None);
            }
            tape.end_row();
        }
        let first_of = |row: usize| {
            let mut reel = tape.reel_at(row);
            let b = reel.block(row * 16, 0, 16)?;
            let (_, coefs) = reel.transform()?;
            Some((
                b.row(),
                coefs.first().map(|&word| word >> 10),
                reel.palettes()[0][0],
            ))
        };
        assert_eq!(first_of(0), Some((0, Some(1), 77)));
        assert_eq!(
            first_of(1),
            None,
            "a row with no block gives none of the next"
        );
        assert_eq!(first_of(2), Some((32, Some(3), 0)));
        assert_eq!(first_of(3), None);
        assert_eq!(first_of(9), None, "a row never marked");
        // Forgetting what was read forgets the rows.
        tape.clear();
        assert!(tape.reel_at(1).block(16, 0, 16).is_none() && tape.rows.is_empty());
    });
}
