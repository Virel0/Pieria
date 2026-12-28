use super::super::{Inverse, book};
use crate::simd::{self, Work};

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
        fn of(
            block: &mut [i32],
            (n, tx_type, lossless, rows): (usize, u8, bool, usize),
        ) -> Inverse<'_> {
            Inverse {
                block,
                n,
                tx_type,
                lossless,
                rows,
            }
        }
        let shape = (n, tx_type, lossless, rows);
        let mut one = block.clone();
        of(&mut one, shape).run::<i32>(());
        assert_eq!(one, by_the_book, "round {round}: n {n}, type {tx_type}");
        let mut wide = block.clone();
        of(&mut wide, shape).run::<i64>(());
        assert_eq!(
            wide, by_the_book,
            "round {round}: n {n}, type {tx_type}, 64 bits"
        );
        let mut four = block.clone();
        simd::work_twin(of(&mut four, shape));
        assert_eq!(
            four, by_the_book,
            "round {round}: n {n}, type {tx_type}, four lanes"
        );
        simd::work(of(&mut block, shape));
        assert_eq!(
            block, by_the_book,
            "round {round}: n {n}, type {tx_type}, registers"
        );
    }
}
