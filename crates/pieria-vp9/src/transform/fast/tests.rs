use super::super::{Inverse, InverseAdd, book};
use crate::simd::{self, Work};

/// A transform to run.
fn of(block: &mut [i32], (n, tx_type, lossless, rows): (usize, u8, bool, usize)) -> Inverse<'_> {
    Inverse {
        block,
        n,
        tx_type,
        lossless,
        rows,
    }
}

#[test]
fn the_fast_transforms_are_the_book_s() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as i32
    };
    for round in 0..if cfg!(miri) { 16 } else { 400 } {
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

/// The block transformed as the specification words it and added to `dst`, held to bytes.
fn worded_add(
    block: &[i32],
    (n, tx_type, lossless): (usize, u8, bool),
    dst: &mut [u8],
    stride: usize,
) {
    let mut residual = block.to_vec();
    book::inverse(&mut residual, n, tx_type, lossless);
    for (row, residual) in dst.chunks_mut(stride).zip(residual.chunks(1 << n)) {
        for (out, &r) in row.iter_mut().zip(residual) {
            *out = (i32::from(*out) + r).clamp(0, 255) as u8;
        }
    }
}

/// A transform to run and add to `dst`.
fn adding<'a, 'd>(
    block: &'a mut [i32],
    shape: (usize, u8, bool, usize),
    dst: &'d mut [u8],
    stride: usize,
) -> InverseAdd<'a, 'd, u8> {
    InverseAdd {
        job: of(block, shape),
        dst,
        stride,
        max: 255,
    }
}

#[test]
fn the_transform_in_registers_adds_what_the_book_s_does() {
    let mut seed = 0xC0FF_EE11_D00D_F00Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as i32
    };
    for round in 0..if cfg!(miri) { 24 } else { 600 } {
        let n = 2 + round % 4;
        let n0 = 1usize << n;
        let lossless = n == 2 && round % 5 == 0;
        let tx_type = if n == 5 { 0 } else { (round / 4 % 4) as u8 };
        let rows = if round % 7 == 0 {
            1
        } else {
            1 + next().unsigned_abs() as usize % n0
        };
        let mut block = vec![0i32; n0 * n0];
        let most = [3, 40, 300][round % 3];
        for slot in block.iter_mut().take(rows * n0) {
            if next() % 3 == 0 {
                *slot = next() % (most + 1) - most / 2;
            }
            // One coefficient alone, too.
            if round % 11 == 0 {
                break;
            }
        }
        // What lies between the block's rows stays as it was.
        let stride = n0 + (round % 3) * 5;
        let dst: Vec<u8> = (0..stride * n0).map(|_| next() as u8).collect();
        let mut wanted = dst.clone();
        worded_add(&block, (n, tx_type, lossless), &mut wanted, stride);
        let shape = (n, tx_type, lossless, rows);
        let (mut vector, mut plain) = (dst.clone(), dst.clone());
        let before = block.clone();
        simd::both(adding(&mut block, shape, &mut vector, stride));
        simd::both_twin(adding(&mut block, shape, &mut plain, stride));
        assert_eq!(block, before);
        assert_eq!(vector, plain, "round {round}: n {n}, type {tx_type}");
        assert_eq!(
            plain, wanted,
            "round {round}: n {n}, type {tx_type}, rows {rows}"
        );
    }
}
