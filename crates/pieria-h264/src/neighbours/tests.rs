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

/// Every MBAFF picture of 3 pairs across and 2 down with each pattern of field pairs, the
/// pairs in `other` (by their top macroblocks' grid indices) decoded in slice 2.
fn every_picture(other: &[usize]) -> impl Iterator<Item = Current> {
    let tops = [0, 1, 2, 6, 7, 8];
    (0..1 << tops.len()).map(move |bits| {
        let fields: Vec<usize> = (0..tops.len())
            .filter(|i| bits >> i & 1 == 1)
            .map(|i| tops[i])
            .collect();
        let mut pic = picture(&fields);
        for &t in other {
            pic.mbs[t].slice = 2;
            pic.mbs[t + 3].slice = 2;
        }
        pic
    })
}

/// Every lookup a macroblock `g` makes around itself: luma blocks from their top left and
/// bottom right samples, chroma blocks, and `mbAddrA` and `mbAddrB`. Where `afresh`, nothing
/// kept from an earlier lookup answers any of them.
fn lookups(pic: &Current, g: usize, afresh: bool) -> Vec<Option<(usize, usize, usize)>> {
    use crate::picture::Pairs;
    let ask = |lookup: &dyn Fn() -> Option<(usize, usize, usize)>| {
        if afresh {
            pic.seen.forget();
        }
        lookup()
    };
    let (x, y) = ((g % 3 * 4) as isize, (g / 3 * 4) as isize);
    let mut out = Vec::new();
    for dy in -2..6 {
        for dx in -2..6 {
            out.push(ask(&|| pic.block_at::<Pairs>(x + dx, y + dy, g, 16, 1)));
            out.push(ask(&|| pic.corner::<Pairs>(x + dx, y + dy, g, 16, 1)));
        }
    }
    let (cx, cy) = (x / 2, y / 2);
    for dy in -2..3 {
        for dx in -2..3 {
            let chroma = || pic.chroma_block::<Pairs>(cx + dx, cy + dy, g, 1);
            out.push(ask(&|| chroma().map(|(n, i)| (n, i, 0))));
        }
    }
    for above in [false, true] {
        out.push(ask(&|| {
            pic.neighbour::<Pairs>(g, above, 1).map(|n| (n, 0, 0))
        }));
    }
    out
}

#[test]
fn lookups_kept_for_a_macroblock_are_what_finding_them_afresh_gives() {
    for other in [&[][..], &[1, 6], &[0, 2, 8]] {
        for pic in every_picture(other) {
            for g in 6..12 {
                let fresh = lookups(&pic, g, true);
                // Asked again and again, and between the lookups of the other macroblock of
                // the pair, as a CABAC pair with a skipped top macroblock asks.
                pic.seen.forget();
                let pair = if g < 9 { g + 3 } else { g - 3 };
                for _ in 0..2 {
                    assert_eq!(lookups(&pic, g, false), fresh, "macroblock {g}");
                    lookups(&pic, pair, false);
                }
            }
        }
    }
}

#[test]
fn lines_left_are_all_there_or_none_without_constrained_intra_prediction() {
    for other in [&[][..], &[1, 6]] {
        for pic in every_picture(other) {
            for g in 6..12 {
                for (max, end) in [((16, 16), 18), ((8, 8), 10)] {
                    for first in -2..end {
                        for last in first..end {
                            let each =
                                (first..last).all(|yn| locate(&pic, g, (-1, yn), max, 1).is_some());
                            let all = left_usable(&pic, g, first..last, max, (1, false));
                            assert_eq!(all, each, "macroblock {g}, lines {first}..{last}");
                        }
                    }
                }
            }
        }
    }
}
