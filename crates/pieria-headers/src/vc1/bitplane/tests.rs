//! Bitplanes built bit by bit, as clause 8.7 codes them.

use super::*;
use crate::test_bits::pack;

/// Reads `fields` as a bitplane of `cols` by `rows`, giving it and the bits read.
fn read_plane(fields: &[(u64, u32)], cols: usize, rows: usize) -> (Plane, u64) {
    let data = pack(fields);
    let mut r = BitReader::new(&data);
    let plane = read(&mut r, cols, rows).unwrap();
    (plane, r.position())
}

fn bits(plane: &Plane) -> &[u8] {
    match plane {
        Plane::Bits(b) => b,
        Plane::Raw => panic!("a raw plane"),
    }
}

#[test]
fn raw_mode_leaves_the_bits_to_the_macroblocks() {
    // INVERT, then IMODE 0000b.
    let (plane, read) = read_plane(&[(1, 1), (0, 4), (0xFF, 8)], 4, 4);
    assert_eq!(plane, Plane::Raw);
    assert_eq!(read, 5);
}

#[test]
fn norm2_reads_a_lone_first_bit_then_pairs() {
    // Five symbols: a lone 1, then the pairs 00 (0b) and 10 (100b).
    let fields = [(0, 1), (2, 2), (1, 1), (0, 1), (4, 3)];
    let (plane, read) = read_plane(&fields, 5, 1);
    assert_eq!(bits(&plane), &[1, 0, 0, 1, 0]);
    assert_eq!(read, 1 + 2 + 1 + 1 + 3);
    // Inverted, with the pair 01 (101b).
    let fields = [(1, 1), (2, 2), (5, 3), (3, 2)];
    let (plane, _) = read_plane(&fields, 2, 2);
    assert_eq!(bits(&plane), &[1, 0, 0, 0]);
}

#[test]
fn row_skip_and_column_skip_send_rows_and_columns_with_a_bit_set() {
    // Rowskip (010b), three rows of 3: skipped, 101, skipped.
    let fields = [(0, 1), (2, 3), (0, 1), (1, 1), (5, 3), (0, 1)];
    let (plane, _) = read_plane(&fields, 3, 3);
    assert_eq!(bits(&plane), &[0, 0, 0, 1, 0, 1, 0, 0, 0]);
    // Colskip (011b), inverted: column 1 sent as 01, the others skipped.
    let fields = [(1, 1), (3, 3), (0, 1), (1, 1), (1, 2), (0, 1)];
    let (plane, _) = read_plane(&fields, 3, 2);
    assert_eq!(bits(&plane), &[1, 1, 1, 1, 0, 1]);
}

/// Table 81's code for tile value `k`, as (value, width).
fn tile_code(k: usize) -> (u64, u32) {
    let (escape, code, length) = TILES[k];
    if escape == 0 {
        (u64::from(code), u32::from(length))
    } else {
        (
            (u64::from(escape) << length) | u64::from(code),
            5 + u32::from(length),
        )
    }
}

#[test]
fn table_81_is_one_code_for_each_tile() {
    for (k, &(escape, _, _)) in TILES.iter().enumerate() {
        let set = k.count_ones();
        // Fewer than three bits set: a code of its own; three: escape 00010b then five bits;
        // more: escape 00011b then the code of the complement.
        match set {
            0..=2 => assert_eq!(escape, 0, "{k}"),
            3 => assert_eq!((escape, TILES[k].2), (2, 5), "{k}"),
            _ => {
                let complement = TILES[63 - k];
                assert_eq!(escape, 3, "{k}");
                assert_eq!(
                    (TILES[k].1, TILES[k].2),
                    (complement.1, complement.2),
                    "{k}"
                );
            }
        }
    }
    // No code begins another.
    for a in 0..64 {
        for b in 0..64 {
            let ((ca, la), (cb, lb)) = (tile_code(a), tile_code(b));
            if a != b && la <= lb {
                assert_ne!(ca, cb >> (lb - la), "{a} begins {b}");
            }
        }
    }
}

#[test]
fn norm6_tiles_three_by_two_with_a_skip_column() {
    // 4 by 2: one column-skip column at the left, then one 3x2 tile at x 1.
    let k = 0b100_011; // bits 0, 1 and 5: (1,0), (2,0) and (3,1)
    let mut fields = vec![(0, 1), (3, 2), tile_code(k)];
    fields.extend([(1, 1), (2, 2)]); // column 0 sent: 1, 0
    let (plane, _) = read_plane(&fields, 4, 2);
    assert_eq!(bits(&plane), &[1, 1, 1, 0, 0, 0, 0, 1]);
}

#[test]
fn norm6_tiles_two_by_three_where_only_the_rows_divide_by_three() {
    // 2 by 3: one vertical tile. k = 1 + 8: positions 0 (0,0) and 3 (1,1).
    let fields = [(0, 1), (3, 2), tile_code(9)];
    let (plane, _) = read_plane(&fields, 2, 3);
    assert_eq!(bits(&plane), &[1, 0, 0, 1, 0, 0]);
}

#[test]
fn norm6_leaves_a_skip_row_at_the_top_of_an_odd_height() {
    // 3 by 3: rows and columns divide by three, so 3x2 tiles from row 1, and row 0 row-skip.
    let fields = [(1, 1), (3, 2), tile_code(63), (1, 1), (2, 3)];
    let (plane, _) = read_plane(&fields, 3, 3);
    // Before inverting: row 0 = 010, rows 1 and 2 all set; inverted.
    assert_eq!(bits(&plane), &[1, 0, 1, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn diff2_predicts_from_the_left_above_and_invert() {
    // 3 by 2, Diff-2 (001b) with INVERT 1 as A. Differences, by Norm-2 pairs: 00 10 01.
    let fields = [(1, 1), (1, 3), (0, 1), (4, 3), (5, 3)];
    let (plane, _) = read_plane(&fields, 3, 2);
    // d = 0 0 1 / 0 0 1. b(0,0) = A ^ 0 = 1; b(1,0) = left 1 ^ 0 = 1; b(2,0) = 1 ^ 1 = 0;
    // b(0,1) = above 1 ^ 0 = 1; b(1,1): left 1, above 1, same: 1 ^ 0 = 1;
    // b(2,1): left 1, above 0, differ: A 1 ^ 1 = 0.
    assert_eq!(bits(&plane), &[1, 1, 0, 1, 1, 0]);
}
