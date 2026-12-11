#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

#[test]
fn each_book_is_prefix_free_and_misses_two_patterns() {
    for (book, codes) in [BOOK_1, BOOK_2, BOOK_3].iter().enumerate() {
        let table = &LOOKUP[book];
        let missing: Vec<usize> = (0..512).filter(|&i| table[i].1 == 0).collect();
        assert_eq!(missing, [0b0_0000_0000, 0b0_1000_0000], "book {}", book + 1);
        for &(len, bits, value) in codes.iter() {
            let first = usize::from(bits) << (MAX_CODE - u32::from(len));
            assert_eq!(table[first], (value, len));
        }
        let kraft: u32 = codes.iter().map(|&(len, ..)| 512 >> len).sum();
        assert_eq!(kraft, 510);
        let mut values: Vec<i8> = codes.iter().map(|c| c.2).collect();
        values.dedup();
        assert_eq!(values.len(), codes.len());
    }
}
