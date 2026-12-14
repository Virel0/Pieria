use pieria_core::Limits;

use super::*;
use crate::picture::Kind;

/// An MBAFF picture of 3 pairs across and 2 pair rows down (grid 3 by 4), every macroblock
/// decoded in slice 1, the pairs whose top macroblocks' grid indices are in `fields` field
/// pairs.
fn picture(fields: &[usize]) -> Current {
    let mut pic = Current::new(3, 4, &Limits::default()).unwrap();
    pic.mbaff = true;
    for (g, m) in pic.mbs.iter_mut().enumerate() {
        m.slice = 1;
        m.kind = Kind::Inter;
        let top = (g / 3) / 2 * 6 + g % 3;
        m.field = fields.contains(&top);
    }
    pic
}

#[test]
fn frame_macroblocks_next_to_field_pairs_take_lines_in_turn() {
    // The current pair at (1, 1): grid rows 2 and 3, top 7, bottom 10. Its left pair (top 6,
    // bottom 9) is a field pair.
    let pic = picture(&[6]);
    // The top frame macroblock: even lines from the top field macroblock, odd from the bottom.
    assert_eq!(locate(&pic, 7, (-1, 0), (16, 16), 1), Some((6, 15, 0)));
    assert_eq!(locate(&pic, 7, (-1, 5), (16, 16), 1), Some((9, 15, 2)));
    // The bottom frame macroblock: lines 16 to 31 of the pair.
    assert_eq!(locate(&pic, 10, (-1, 0), (16, 16), 1), Some((6, 15, 8)));
    assert_eq!(locate(&pic, 10, (-1, 3), (16, 16), 1), Some((9, 15, 9)));
    // Above-left of the bottom one: line 15 of the pair, the bottom field's line 7.
    assert_eq!(locate(&pic, 10, (-1, -1), (16, 16), 1), Some((9, 15, 7)));
    // Above the bottom frame macroblock is the top one; above-right of it, nothing.
    assert_eq!(locate(&pic, 10, (3, -1), (16, 16), 1), Some((7, 3, 15)));
    assert_eq!(locate(&pic, 10, (16, -1), (16, 16), 1), None);
}

#[test]
fn field_macroblocks_next_to_frame_pairs_take_their_parity() {
    // The current pair (top 7, bottom 10) is a field pair; the pairs around it are frames.
    let pic = picture(&[7]);
    // The top field macroblock's line 9 is frame line 18: the bottom left macroblock's line 2.
    assert_eq!(locate(&pic, 7, (-1, 9), (16, 16), 1), Some((9, 15, 2)));
    // The bottom field macroblock's line 3 is frame line 7.
    assert_eq!(locate(&pic, 10, (-1, 3), (16, 16), 1), Some((6, 15, 7)));
    // Above the top field macroblock, in its parity: the pair above's line 30.
    assert_eq!(locate(&pic, 7, (0, -1), (16, 16), 1), Some((4, 0, 14)));
    // Above the bottom field macroblock: line 31.
    assert_eq!(locate(&pic, 10, (0, -1), (16, 16), 1), Some((4, 0, 15)));
    // Chroma: the top field macroblock's chroma line 5 is the bottom left's chroma line 2.
    assert_eq!(locate(&pic, 7, (-1, 5), (8, 8), 1), Some((9, 7, 2)));
}

#[test]
fn pairs_outside_the_picture_or_slice_are_not_there() {
    let mut pic = picture(&[]);
    assert_eq!(locate(&pic, 0, (-1, 0), (16, 16), 1), None);
    assert_eq!(locate(&pic, 2, (16, -1), (16, 16), 1), None);
    assert_eq!(locate(&pic, 1, (0, -1), (16, 16), 1), None);
    pic.mbs[1].slice = 2;
    assert_eq!(locate(&pic, 7, (0, -1), (16, 16), 1), None);
    // Inside the macroblock, its own place.
    assert_eq!(locate(&pic, 7, (4, 8), (16, 16), 1), Some((7, 4, 8)));
}

#[test]
fn chroma_halves_next_to_a_frame_pair_take_its_two_macroblocks() {
    // The current pair (top 7, bottom 10) is a field pair; its left pair (top 6, bottom 9) is
    // a frame pair whose top macroblock is intra and bottom inter.
    let mut pic = picture(&[7]);
    pic.mbs[6].kind = Kind::I4x4;
    // Under constrained intra prediction the top four chroma lines of each field macroblock
    // lie left in the intra macroblock, the bottom four in the inter one.
    for g in [7, 10] {
        assert!(left_usable(&pic, g, 0..4, (8, 8), (1, true)));
        assert!(!left_usable(&pic, g, 4..8, (8, 8), (1, true)));
        assert!(!left_usable(&pic, g, 0..16, (16, 16), (1, true)));
        assert!(left_usable(&pic, g, 0..8, (8, 8), (1, false)));
    }
}
