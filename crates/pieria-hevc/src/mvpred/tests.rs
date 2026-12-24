//! Vector scaling and the rules for long-term reference pictures against 8.5.3.2.7 and
//! 8.5.3.2.9, and the one neighbour a block of its own coding block can't use (6.4.2). No
//! stream at hand holds a long-term reference picture or four inter prediction blocks, so
//! these rules are checked here.

use super::*;

fn short(poc: i32) -> RefEntry {
    RefEntry {
        poc,
        long_term: false,
        slot: 0,
    }
}

fn long(poc: i32) -> RefEntry {
    RefEntry {
        poc,
        long_term: true,
        slot: 0,
    }
}

#[test]
fn vectors_scale_by_8_179_to_8_183() {
    // Twice as far: tx = (16384 + 1) / 2 = 8192, factor (4 * 8192 + 32) >> 6 = 512: doubled.
    assert_eq!(scaled([10, -7], 2, 4), [20, -14]);
    // Half as far: tx = (16384 + 2) / 4 = 4096, factor 128: halved, a half rounding towards
    // zero ((|product| + 127) >> 8).
    assert_eq!(scaled([10, -7], 4, 2), [5, -3]);
    assert_eq!(scaled([1, -1], 4, 2), [0, 0]);
    assert_eq!(scaled([3, -3], 4, 2), [1, -1]);
    // The other way in time: negated.
    assert_eq!(scaled([10, -7], 2, -2), [-10, 7]);
    // Distances are clipped to −128..127 and the factor to −4096..4095.
    assert_eq!(scaled([100, 0], 1000, 127), scaled([100, 0], 127, 127));
    assert_eq!(scaled([64, 0], 1, 100), [1024, 0]);
    // The result is clipped to 16 bits.
    assert_eq!(scaled([30000, -30000], 1, 16), [32767, -32768]);
    // A distance of 0, which no conformant stream has, leaves the vector.
    assert_eq!(scaled([3, 4], 0, 5), [3, 4]);
}

#[test]
fn temporal_vectors_follow_8_5_3_2_9() {
    let mv = [16, -8];
    // The collocated block refers 2 back from order count 8; the current picture, at 4, refers
    // 4 back: twice as far.
    assert_eq!(
        temporal_vector(mv, short(6), 8, short(0), 4),
        Some(([32, -16], true))
    );
    // The same distance: as it is.
    assert_eq!(
        temporal_vector(mv, short(6), 8, short(2), 4),
        Some((mv, false))
    );
    // Long-term on one side only: no candidate.
    assert_eq!(temporal_vector(mv, long(6), 8, short(0), 4), None);
    assert_eq!(temporal_vector(mv, short(6), 8, long(0), 4), None);
    // Long-term on both: never scaled, whatever the distances.
    assert_eq!(
        temporal_vector(mv, long(6), 8, long(0), 4),
        Some((mv, false))
    );
}

#[test]
fn spatial_candidates_follow_8_5_3_2_7() {
    let mv = [12, 4];
    // A neighbour's vector to the picture wanted: as it is.
    assert_eq!(spatial_vector(mv, short(4), short(4), 8), Some((mv, false)));
    // To another short-term picture: scaled by the distances from the current picture, 8.
    assert_eq!(
        spatial_vector(mv, short(6), short(4), 8),
        Some(([24, 8], true))
    );
    // Long-term and short-term don't mix.
    assert_eq!(spatial_vector(mv, long(6), short(4), 8), None);
    assert_eq!(spatial_vector(mv, short(6), long(4), 8), None);
    // Two long-term pictures: not scaled.
    assert_eq!(spatial_vector(mv, long(6), long(4), 8), Some((mv, false)));
}

#[test]
fn the_second_of_four_blocks_cant_see_the_third() {
    let block = |part_idx: usize, x: usize, y: usize, part: Part, w: usize, h: usize| Block {
        cb: [32, 16],
        cb_size: 16,
        x,
        y,
        w,
        h,
        part_idx,
        part,
    };
    // The second block, top right, and its neighbour below and left, in the third block.
    let second = block(1, 40, 16, Part::Quarters, 8, 8);
    assert!(second.hides(39, 24));
    // Its neighbour to the left, in the first block, is decoded.
    assert!(!second.hides(39, 23));
    // The fourth block sees all three before it.
    let fourth = block(3, 40, 24, Part::Quarters, 8, 8);
    assert!(!fourth.hides(39, 24) && !fourth.hides(40, 23) && !fourth.hides(39, 23));
    // The second of two blocks hides nothing: its other block is decoded.
    let right = block(1, 40, 16, Part::Columns, 8, 16);
    assert!(!right.hides(39, 31));
}
