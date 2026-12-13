#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

/// `code` at the top of a window, ones after it.
fn window(code: &str) -> u64 {
    let bits = u64::from_str_radix(code, 2).unwrap();
    let len = code.len() as u32;
    (bits << (64 - len)) | (u64::MAX >> len)
}

#[test]
fn every_code_decodes_to_its_value_and_length() {
    for (book, codes) in [(1, &BOOK1[..]), (2, &BOOK2[..]), (3, &BOOK3[..])] {
        for &(value, code) in codes {
            let got = decode(book, window(code));
            assert_eq!(
                got,
                Some((i32::from(value), code.len() as u32)),
                "{book} {code}"
            );
        }
    }
}

#[test]
fn books_are_prefix_free_and_miss_two_nine_bit_patterns() {
    for (book, codes) in [(1, &BOOK1[..]), (2, &BOOK2[..]), (3, &BOOK3[..])] {
        // The Kraft sum, in 512ths.
        let kraft: u32 = codes.iter().map(|(_, c)| 1 << (9 - c.len())).sum();
        assert_eq!(kraft, 510, "book {book}");
        for (i, (_, a)) in codes.iter().enumerate() {
            for (j, (_, b)) in codes.iter().enumerate() {
                assert!(i == j || !b.starts_with(a), "book {book}: {a} starts {b}");
            }
        }
        for missing in ["000000000", "010000000"] {
            assert_eq!(decode(book, window(missing) & !(u64::MAX >> 9)), None);
        }
    }
    assert_eq!(decode(0, 0), None);
    assert_eq!(decode(4, u64::MAX), None);
}
