use super::*;

#[test]
fn sums_of_differences_are_what_they_say() {
    let a: Vec<u8> = (0..64).map(|i| (i * 3) as u8).collect();
    let b: Vec<u8> = (0..64).map(|i| (i * 3 + i % 5) as u8).collect();
    let expected: u32 = (0..64).map(|i| i % 5).sum();
    assert_eq!(sad(a.chunks(8), b.chunks(8), 8), expected);
    // Only the block's own samples count.
    let part: u32 = (0..4)
        .flat_map(|y| (0..4).map(move |x| (y * 8 + x) % 5))
        .sum();
    assert_eq!(sad(a.chunks(8).take(4), b.chunks(8), 4), part);
    let wide: Vec<u16> = b.iter().map(|&v| u16::from(v)).collect();
    let squared: u64 = (0..64).map(|i| (i % 5) * (i % 5)).sum();
    assert_eq!(squares(a.chunks(8), &wide, 8), squared);
    let mut out = vec![0i16; 64];
    residual(a.chunks(8), &wide, 8, &mut out);
    assert!(out.iter().enumerate().all(|(i, &d)| d == -((i % 5) as i16)));
    let mut pred = vec![1000u16, 3, 500];
    add(&mut pred, &[100, -9, -1], 10);
    assert_eq!(pred, [1023, 0, 499]);
}

#[test]
fn a_sum_past_the_most_is_past_it_and_any_other_whole() {
    let a: Vec<u8> = (0..32 * 32).map(|i| (i * 7 % 251) as u8).collect();
    let b: Vec<u8> = (0..32 * 32).map(|i| (i * 11 % 241) as u8).collect();
    let whole = sad(a.chunks(32), b.chunks(32), 32);
    for most in (0..2 * u64::from(whole)).step_by(997) {
        let sum = sad_within(a.chunks(32), b.chunks(32), 32, most);
        assert!(sum == whole || (sum < whole && u64::from(sum) > most));
    }
    let exact = u64::from(whole);
    assert_eq!(sad_within(a.chunks(32), b.chunks(32), 32, exact), whole);
}

/// The Hadamard transform of 8x8 as its matrix says: entry (i, j) is 1 or -1 by the bits i and
/// j share.
fn plain(block: &[i16], n: usize, x0: usize, y0: usize) -> u32 {
    let sign = |i: usize, j: usize| {
        if (i & j).count_ones().is_multiple_of(2) {
            1i64
        } else {
            -1
        }
    };
    let mut sum = 0u64;
    for u in 0..8 {
        for v in 0..8 {
            let mut c = 0i64;
            for y in 0..8 {
                for x in 0..8 {
                    c += sign(u, y) * sign(v, x) * i64::from(block[(y0 + y) * n + x0 + x]);
                }
            }
            sum += c.unsigned_abs();
        }
    }
    sum as u32
}

#[test]
fn hadamard_sums_are_the_matrixs() {
    let mut seed = 1u64;
    for n in [8usize, 16, 32, 64] {
        let block: Vec<i16> = (0..n * n)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((seed >> 40) % 2047) as i16 - 1023
            })
            .collect();
        let tiles = (0..n)
            .step_by(8)
            .flat_map(|y| (0..n).step_by(8).map(move |x| (x, y)));
        let expected: u32 = tiles.map(|(x, y)| plain(&block, n, x, y)).sum();
        assert_eq!(satd(&block, n, false), (expected + 2) >> 2, "{n}");
    }
    assert_eq!(satd(&[0; 64], 8, true), 0);
    // A flat block of 4x4 has one coefficient, 16 times its samples.
    assert_eq!(satd(&[3; 16], 4, true), 24);
}
