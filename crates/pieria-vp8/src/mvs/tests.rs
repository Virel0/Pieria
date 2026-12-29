use super::*;
use crate::boolean::BoolDecoder;
use crate::craft::{Rng, Taste, Writer};
use crate::tables::DEFAULT_MV_PROBS;

fn mv(row: i16, col: i16) -> Mv {
    Mv { row, col }
}

fn mb(reference: u8, mv: Mv) -> Neighbour {
    Neighbour {
        reference,
        mv,
        ..Neighbour::default()
    }
}

/// A reach that holds nothing back.
fn far() -> Reach {
    Reach::of([500, 500], [1000, 1000])
}

#[test]
fn a_long_vector_s_lowest_high_bit_is_read_only_where_it_may_be_0() {
    let probs = &DEFAULT_MV_PROBS;
    // The value, then the bits written of it: long, bits 0 to 2, 9 to 4, and 3 if any of those is 1.
    for (value, wanted) in [
        (13, vec![0, 1, 2]),
        (-9, vec![0, 1, 2]),
        (52, vec![0, 1, 2, 3]),
    ] {
        let mut writer = Writer::new(Rng::new(1), Taste::default());
        let size: i16 = value;
        let bits = size.unsigned_abs();
        writer.put(probs[0][0], true);
        for i in [0, 1, 2, 9, 8, 7, 6, 5, 4] {
            writer.put(probs[0][9 + i], bits >> i & 1 != 0);
        }
        if wanted.len() > 3 {
            writer.put(probs[0][12], bits & 8 != 0);
        }
        writer.put(probs[0][1], value < 0);
        // Across, a short one: 0, which has no sign.
        writer.put(probs[1][0], false);
        writer.put(probs[1][2], false);
        writer.put(probs[1][3], false);
        writer.put(probs[1][4], false);
        writer.put(77, true);
        let data = writer.finish();
        let mut reader = BoolDecoder::new(&data);
        assert_eq!(Mv::read(&mut reader, probs), mv(value, 0));
        assert!(reader.read(77), "{value}");
    }
}

#[test]
fn near_vectors_are_ranked_by_what_speaks_for_them() {
    let none = Neighbour::default();
    let find = |mbs: [&Neighbour; 3]| Near::find(mbs, 1, &[false; 4], &far());
    // Nothing around: nothing found.
    let near = find([&none; 3]);
    assert_eq!((near.nearest, near.near, near.best), Default::default());
    assert_eq!(near.probs, [7, 1, 1, 143]);
    // The same one above and to the left counts four, the corner's one.
    let (a, b) = (mb(1, mv(4, 8)), mb(1, mv(-12, 2)));
    let near = find([&a, &a, &b]);
    assert_eq!((near.nearest, near.near, near.best), (a.mv, b.mv, a.mv));
    assert_eq!(near.probs, [7, 134, 14, 143]);
    // The later one goes first where more speaks for it.
    let near = find([&none, &a, &b]);
    assert_eq!((near.nearest, near.near), (a.mv, b.mv));
    let zero = mb(1, Mv::default());
    let near = find([&zero, &none, &b]);
    assert_eq!((near.nearest, near.best), (b.mv, Mv::default()));
}

#[test]
fn a_vector_of_a_frame_on_the_other_side_is_turned_round() {
    let none = Neighbour::default();
    let golden = mb(2, mv(4, -8));
    let bias = [false, false, true, false];
    let near = Near::find([&golden, &none, &none], 1, &bias, &far());
    assert_eq!(near.nearest, mv(-4, 8));
    let near = Near::find([&golden, &none, &none], 2, &bias, &far());
    assert_eq!(near.nearest, mv(4, -8));
}

#[test]
fn near_vectors_reach_a_macroblock_past_the_frame_and_no_further() {
    let none = Neighbour::default();
    let long = mb(1, mv(-3000, 3000));
    let reach = Reach::of([1, 2], [4, 5]);
    let near = Near::find([&long, &none, &none], 1, &[false; 4], &reach);
    // Two macroblocks above and one more; two to the right and one more, in quarters.
    assert_eq!(near.nearest, mv(-3 * 64, 3 * 64));
}

#[test]
fn the_parts_probabilities_follow_the_vectors_beside_them() {
    let (a, b, zero) = (mv(1, 2), mv(1, 3), Mv::default());
    assert_eq!(part_probs(a, b), &PART_PROBS[0]);
    assert_eq!(part_probs(zero, b), &PART_PROBS[1]);
    assert_eq!(part_probs(a, zero), &PART_PROBS[2]);
    assert_eq!(part_probs(a, a), &PART_PROBS[3]);
    assert_eq!(part_probs(zero, zero), &PART_PROBS[4]);
}
