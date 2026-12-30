//! The 8x8 inverse transform about the size of levels where x86-64's changes from sums in 16
//! bits to sums in 32.

use super::*;

/// A generator of 32-bit numbers from `seed`.
fn generator(mut seed: u32) -> impl FnMut() -> u32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    }
}

/// `level` spread over the `places` of a block, in equal parts with what is over in the first,
/// each with a sign of its own.
fn spread(level: i32, places: &[usize], next: &mut impl FnMut() -> u32) -> [i32; 64] {
    let mut d = [0; 64];
    let part = level / places.len() as i32;
    for (i, &at) in places.iter().enumerate() {
        let first = if i == 0 {
            level % places.len() as i32
        } else {
            0
        };
        let sign = if next().is_multiple_of(2) { 1 } else { -1 };
        d[at] = (part + first) * sign;
    }
    d
}

#[test]
fn the_8x8_inverse_transform_matches_its_twin_about_the_most_16_bits_take() {
    let mut next = generator(0xA409_3822);
    let check = |d: [i32; 64], px: [[u8; 8]; 8]| {
        assert_eq!(idct8_add(&d, &px), idct8_add_twin(&d, &px), "{d:?}");
    };
    // At and next to 14,000, where the sums change; then where a lane's own sum, or a level,
    // no longer fits 16 bits.
    for level in [
        1, 13_999, 14_000, 14_001, 21_000, 32_767, 32_768, 65_536, 200_000,
    ] {
        for at in 0..64 {
            if cfg!(miri) && at % 21 != 0 {
                continue;
            }
            let px = std::array::from_fn(|_| std::array::from_fn(|_| next() as u8));
            check(spread(level, &[at], &mut next), px);
            for count in [2, 5, 16, 64] {
                let places: Vec<usize> = (0..count).map(|i| (at + i * 7) % 64).collect();
                check(spread(level, &places, &mut next), px);
                // Along a row and down a column, whose sums meet in one pass.
                let row: Vec<usize> = (0..count.min(8)).map(|i| at / 8 * 8 + i).collect();
                check(spread(level, &row, &mut next), px);
                let column: Vec<usize> = (0..count.min(8)).map(|i| at % 8 + 8 * i).collect();
                check(spread(level, &column, &mut next), px);
            }
        }
    }
}
