//! Rows written out against the twins, at every place of a cache line and width.

use super::*;
use crate::simd::tests::Random;

#[test]
fn rows_written_out_are_the_twin_s() {
    let mut random = Random(0x3c6e_f372_fe94_f82b);
    for round in 0..if cfg!(miri) { 24 } else { 600 } {
        let stride = 1 + random.below(200) as usize;
        let rows = Rows {
            stride,
            width: random.below(stride as u64 + 1) as usize,
            rows: random.below(5) as usize,
            up: random.below(9) as u32,
        };
        // In every other round the plane ends a row early.
        let len = rows.stride * rows.rows.saturating_sub(round % 2);
        let bytes: Vec<u8> = (0..len).map(|_| random.below(256) as u8).collect();
        let other: Vec<u8> = (0..len).map(|_| random.below(256) as u8).collect();
        let words = |bytes: &[u8]| -> Vec<u16> {
            let words = bytes.iter().map(|&b| (u16::from(b) * 257) & 0xfff);
            words.collect()
        };
        // Where the rows start in a cache line, and a few bytes more or less than they take.
        let (start, slack) = (random.below(70) as usize, random.below(9) as usize);
        for each in [1, 2] {
            for pair in [1, 2] {
                let len = (rows.width * rows.rows * each * pair + slack).saturating_sub(4);
                let (mut got, mut want) = (vec![9; start + len], vec![9; start + len]);
                match (each, pair) {
                    (1, 1) => {
                        plain(&bytes, rows, &mut got[start..]);
                        plain_twin(&bytes, rows, &mut want[start..]);
                    }
                    (1, _) => {
                        paired(&bytes, &other, rows, &mut got[start..]);
                        paired_twin(&bytes, &other, rows, &mut want[start..]);
                    }
                    (_, 1) => {
                        plain(&words(&bytes), rows, &mut got[start..]);
                        plain_twin(&words(&bytes), rows, &mut want[start..]);
                    }
                    _ => {
                        let (u, v) = (words(&bytes), words(&other));
                        paired(&u, &v, rows, &mut got[start..]);
                        paired_twin(&u, &v, rows, &mut want[start..]);
                    }
                }
                assert_eq!(got, want, "{rows:?}, {each} by {pair} from {start}");
            }
        }
    }
}

#[test]
fn a_row_of_words_is_written_low_byte_first_and_raised() {
    let rows = Rows {
        stride: 3,
        width: 2,
        rows: 2,
        up: 6,
    };
    let mut out = [0; 8];
    plain(&[1u16, 2, 99, 3, 0x3ff, 99], rows, &mut out);
    assert_eq!(out, [0x40, 0, 0x80, 0, 0xc0, 0, 0xc0, 0xff]);
    let mut out = [0; 8];
    paired(
        &[7u8, 8, 99, 9, 10, 99],
        &[1, 2, 99, 3, 4, 99],
        rows,
        &mut out,
    );
    assert_eq!(out, [7, 1, 8, 2, 9, 3, 10, 4]);
}
