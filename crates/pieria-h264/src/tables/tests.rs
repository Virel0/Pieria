use super::*;

fn is_permutation(values: impl Iterator<Item = u8>, n: usize) -> bool {
    let mut seen = vec![false; n];
    for v in values {
        let Some(s) = seen.get_mut(usize::from(v)) else {
            return false;
        };
        if *s {
            return false;
        }
        *s = true;
    }
    seen.iter().all(|&s| s)
}

#[test]
fn scans_visit_every_position_once() {
    assert!(is_permutation(ZIGZAG_4X4.iter().copied(), 16));
    assert!(is_permutation(ZIGZAG_8X8.iter().copied(), 64));
}

#[test]
fn coded_block_patterns_map_one_to_one() {
    assert!(is_permutation(CBP_CODES.iter().map(|c| c[0]), 48));
    assert!(is_permutation(CBP_CODES.iter().map(|c| c[1]), 48));
}

#[test]
fn block_indices_invert_positions() {
    for (blk, &(x, y)) in BLOCK_XY.iter().enumerate() {
        assert_eq!(usize::from(BLOCK_INDEX[usize::from(4 * y + x)]), blk);
    }
}

#[test]
fn chroma_qp_follows_table_8_15() {
    assert_eq!(chroma_qp(29, 0), 29);
    assert_eq!(chroma_qp(30, 0), 29);
    assert_eq!(chroma_qp(39, 0), 35);
    assert_eq!(chroma_qp(51, 0), 39);
    assert_eq!(chroma_qp(51, 12), 39);
    assert_eq!(chroma_qp(0, -12), 0);
    assert_eq!(chroma_qp(40, -2), 35);
}

#[test]
fn norm_adjust_classes() {
    assert_eq!(
        [norm_4x4(0, 0), norm_4x4(0, 5), norm_4x4(0, 1)],
        [10, 16, 13]
    );
    assert_eq!(norm_8x8(5, 0), 36);
    assert_eq!(norm_8x8(5, 9), 32);
    assert_eq!(norm_8x8(5, 18), 58);
    assert_eq!(norm_8x8(5, 1), 34);
    assert_eq!(norm_8x8(5, 2), 46);
    assert_eq!(norm_8x8(5, 3), 34);
    assert_eq!(norm_8x8(5, 10), 43);
}

#[test]
fn interleaved_8x8_parts_follow_the_8x8_scan() {
    for (b, part) in ZIGZAG_8X8_PARTS.iter().enumerate() {
        for (i, &pos) in part.iter().enumerate() {
            assert_eq!(pos, ZIGZAG_8X8[4 * i + b]);
        }
    }
    assert!(
        CODED_ORDER
            .iter()
            .enumerate()
            .all(|(i, &p)| usize::from(p) == i)
    );
}

#[test]
fn field_scans_visit_every_position_once_and_split_as_the_zig_zag() {
    assert!(is_permutation(FIELD_4X4.iter().copied(), 16));
    assert!(is_permutation(FIELD_8X8.iter().copied(), 64));
    for (b, part) in FIELD_8X8_PARTS.iter().enumerate() {
        for (i, &pos) in part.iter().enumerate() {
            assert_eq!(pos, FIELD_8X8[4 * i + b]);
        }
    }
}

#[test]
fn field_scans_go_down_before_across() {
    // The field scan reads each column further down than the zig-zag does: its first
    // coefficients after DC are the ones below it (figure 8-9).
    assert_eq!(&FIELD_4X4[..4], &[0, 4, 1, 8]);
    assert_eq!(&FIELD_8X8[..4], &[0, 8, 16, 1]);
}
