use super::*;
use crate::tables::{SCAN, TABLES};

/// Bits from a string of `0` and `1`, spaces ignored, padded with zeros.
fn bytes(code: &str) -> Vec<u8> {
    let bits: Vec<bool> = code
        .bytes()
        .filter(|b| *b != b' ')
        .map(|b| b == b'1')
        .collect();
    let mut out = vec![0u8; bits.len().div_ceil(8) + 4];
    for (i, b) in bits.iter().enumerate() {
        out[i / 8] |= u8::from(*b) << (7 - i % 8);
    }
    out
}

fn setup(weights: &[u8; 64], scale: i32) -> Setup<'_> {
    Setup {
        scan: &SCAN[0],
        weights,
        scale,
        mpeg1: false,
    }
}

#[test]
fn reads_a_non_intra_block() {
    // First coefficient "1s" (run 0, level -1), then "0101s" (run 2, level 1), End of block.
    let data = bytes("11 01010 10");
    let mut bits = Bits::new(&data);
    let mut block = Block::default();
    let w = [16; 64];
    non_intra(&mut bits, &TABLES.dct[0], &setup(&w, 2), &mut block).unwrap();
    assert_eq!(bits.position(), 9);
    // F = ((2 * level + sign) * 16 * 2) / 32: -3 at place 0, 3 at scan place 3, which is (2, 0).
    assert_eq!(block.f[0], -3);
    assert_eq!(block.f[16], 3);
    // The sum, 0, is even: F[7][7] toggles from 0 to 1.
    assert_eq!(block.f[63], 1);
    assert_eq!(block.rows, 0b1000_0101);
    block.clear();
    assert_eq!(block.f, [0; 64]);
}

#[test]
fn reads_an_intra_block_with_an_escape() {
    // Luma DC size 2 ("01") with differential "01" (-2), then Escape, run 5, level -100, End.
    let data = bytes("01 01 000001 000101 111110011100 10");
    let mut bits = Bits::new(&data);
    let mut block = Block::default();
    let mut predictor = 128;
    let w = [16; 64];
    let s = setup(&w, 4);
    let dc = Dc {
        luma: true,
        predictor: &mut predictor,
        mult: 8,
    };
    intra(&mut bits, &TABLES, &s, &TABLES.dct[0], dc, &mut block).unwrap();
    assert_eq!(predictor, 126);
    assert_eq!(block.f[0], 126 * 8);
    // (2 * -100 * 16 * 4) / 32 = -400, at place 6 of the zigzag scan.
    assert_eq!(block.f[usize::from(SCAN[0][6])], -400);
    // 1008 - 400 is even: F[7][7] becomes 1.
    assert_eq!(block.f[63], 1);
}

#[test]
fn refuses_runs_past_the_block() {
    let data = bytes("11 000001 111111 000000000001 10");
    let mut bits = Bits::new(&data);
    let w = [16; 64];
    let mut block = Block::default();
    let mut s = setup(&w, 2);
    s.scan = &SCAN[1];
    assert_eq!(
        non_intra(&mut bits, &TABLES.dct[0], &s, &mut block),
        Err(Corrupt)
    );
}

#[test]
fn the_last_coefficient_flips_the_same_where_a_zero_was_put_there() {
    for (put, want) in [(0, 1), (1, 0), (2, 3), (-3, -4)] {
        let coefficients = [(0, 40), (9, -7), (63, put)];
        let mut flipped = Block::default();
        flipped.fill(coefficients.into_iter());
        flipped.flip_last_filled();
        assert_eq!(flipped.f[63], want);
        let listed = &flipped.list[..flipped.count];
        assert_eq!(listed, [0, 9, 63], "{put} put");
        flipped.clear();
        assert_eq!(flipped.f, [0; 64]);
    }
}
