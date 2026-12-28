use super::super::book;
use super::*;

#[test]
fn the_fast_transforms_are_the_book_s() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as i32
    };
    for round in 0..400 {
        let n = 2 + round % 4;
        let n0 = 1usize << n;
        let lossless = n == 2 && round % 5 == 0;
        let tx_type = if n == 5 { 0 } else { (round / 4 % 4) as u8 };
        // Few coefficients, or many small ones, as far down as `rows` rows.
        let rows = if round % 7 == 0 {
            1
        } else {
            1 + next().unsigned_abs() as usize % n0
        };
        let mut block = vec![0i32; n0 * n0];
        let most = [3, 40, 600][round % 3];
        for slot in block.iter_mut().take(rows * n0) {
            if next() % 3 == 0 {
                *slot = next() % (most + 1) - most / 2;
            }
            // Rows of their first number alone, too.
            if round % 11 == 0 {
                break;
            }
        }
        let mut by_the_book = block.clone();
        book::inverse(&mut by_the_book, n, tx_type, lossless);
        let mut narrow = block.clone();
        inverse::<i32>(&mut narrow, n, tx_type, lossless, rows);
        assert_eq!(narrow, by_the_book, "round {round}: n {n}, type {tx_type}");
        inverse::<i64>(&mut block, n, tx_type, lossless, rows);
        assert_eq!(
            block, by_the_book,
            "round {round}: n {n}, type {tx_type}, 64 bits"
        );
    }
}
