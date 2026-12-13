#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

#[test]
fn dither_from_a_single_bit_seed() {
    let mut seed = 1;
    let pairs: Vec<(i32, i32)> = (0..8).map(|_| dither(&mut seed)).collect();
    let first: Vec<i32> = pairs.iter().map(|p| p.0).collect();
    let second: Vec<i32> = pairs.iter().map(|p| p.1).collect();
    assert_eq!(first, [0, 2, 0, 0, 8, 66, 0, -92]);
    assert_eq!(second, [0, 0, -124, 32, 8, 18, 0, 0]);
}

#[test]
fn noise_values_and_where_matrices_take_them() {
    let mut seed = 0;
    let mut noise = [0; MAX_NOISE];
    fill(&mut seed, &mut noise, 64);
    assert!(noise[..64].iter().all(|&v| v == 30), "index 0 throughout");
    // The seed whose first index is 1: bit 15.
    let mut seed = 1 << 15;
    fill(&mut seed, &mut noise, 64);
    assert_eq!(noise[0], 51);
    let one: Vec<usize> = (0..4).map(|s| index(0, 1, s, 64)).collect();
    assert_eq!(one, [1, 4, 7, 10]);
    let first_of_two: Vec<usize> = (0..4).map(|s| index(0, 2, s, 64)).collect();
    assert_eq!(first_of_two, [2, 7, 12, 17]);
    assert_eq!(index(0, 1, 30, 64), 91 % 64);
}
