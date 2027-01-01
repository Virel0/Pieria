use super::{sad, sad_mean, sad_mean_twin, sad_twin};
use crate::simd::levels;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u16 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as u16
    }
}

#[test]
fn sums_over_rows_equal_the_twins_for_any_16_bits() {
    let mut rng = Lcg(11);
    for n in [0, 1, 7, 8, 9, 15, 16, 17, 31, 32, 64, 100, 4096] {
        let mut row = |mask: u16| -> Vec<u16> { (0..n).map(|_| rng.next() & mask).collect() };
        // Samples as a frame holds them, and any 16 bits.
        for mask in [255, 1023, u16::MAX] {
            let (s, a, b) = (row(mask), row(mask), row(mask));
            for at in levels() {
                assert_eq!(sad(at, &s, &a), sad_twin(&s, &a), "{n} {mask} {at:?}");
                let mean = sad_mean_twin(&s, &a, &b);
                assert_eq!(sad_mean(at, &s, &a, &b), mean, "{n} {mask} {at:?}");
            }
        }
        // The largest differences, each way, and a mean that rounds up from the largest.
        let (zeros, full) = (vec![0u16; n], vec![u16::MAX; n]);
        let nearly = vec![u16::MAX - 1; n];
        for at in levels() {
            assert_eq!(sad(at, &zeros, &full), 65_535 * n as u32);
            assert_eq!(sad(at, &full, &zeros), 65_535 * n as u32);
            assert_eq!(sad_mean(at, &zeros, &full, &nearly), 65_535 * n as u32);
            assert_eq!(sad_mean(at, &full, &zeros, &zeros), 65_535 * n as u32);
            assert_eq!(sad_mean(at, &full, &full, &full), 0);
        }
    }
}

#[test]
fn a_mean_rounds_up_and_unequal_lengths_take_the_shortest() {
    for at in levels() {
        // (3 + 4) / 2 rounds up to 4; (0 + 1) / 2 to 1.
        assert_eq!(sad_mean(at, &[4, 0, 9], &[3, 0, 9], &[4, 1, 9]), 1);
        assert_eq!(sad_mean(at, &[10; 9], &[3; 9], &[4; 9]), 54);
        assert_eq!(sad(at, &[1, 2, 3], &[0, 0]), 3);
        assert_eq!(sad_mean(at, &[5, 5, 5], &[1, 1], &[3]), 3);
        assert_eq!(sad(at, &[], &[1]), 0);
    }
}

#[test]
fn squares_equal_the_sums_of_wider_samples() {
    use super::sse;
    let mut rng = Lcg(21);
    for n in [0, 1, 7, 8, 63, 64, 255, 256, 257, 1024, 4096] {
        for mask in [255, 1023, 4095] {
            let mut row = || -> Vec<u16> { (0..n).map(|_| rng.next() & mask).collect() };
            let (a, b) = (row(), row());
            let wide = |v: &[u16]| v.iter().map(|&s| i32::from(s)).collect::<Vec<_>>();
            let twin = crate::simd::plain::sse(&wide(&a), &wide(&b));
            assert_eq!(sse(&a, &b), twin, "{n} {mask}");
        }
        // The largest differences, whose sum over 256 samples nearly fills 32 bits.
        let (zeros, full) = (vec![0u16; n], vec![4095u16; n]);
        assert_eq!(sse(&zeros, &full), 4095 * 4095 * n as u64);
        assert_eq!(sse(&full, &zeros), 4095 * 4095 * n as u64);
    }
    assert_eq!(sse(&[9, 9, 9], &[7, 8]), 5);
}

#[test]
fn a_sum_past_32_bits_is_the_twins_modulo_2_to_the_32() {
    // 65,537 of the largest difference is the last sum 32 bits hold; past it both wrap.
    for n in [65_537usize, 65_538, 65_544] {
        let (zeros, full) = (vec![0u16; n], vec![u16::MAX; n]);
        let sum = (65_535 * n as u64) as u32;
        for at in levels() {
            assert_eq!(sad(at, &full, &zeros), sum, "{n} {at:?}");
            assert_eq!(sad_mean(at, &zeros, &full, &full), sum, "{n} {at:?}");
        }
        assert_eq!(sad_twin(&full, &zeros), sum);
        assert_eq!(sad_mean_twin(&zeros, &full, &full), sum);
    }
    assert_eq!(
        sad_twin(&vec![u16::MAX; 65_537], &vec![0; 65_537]),
        u32::MAX
    );
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc rows -- --ignored"]
fn time_the_sums_over_rows() {
    use std::time::Instant;
    let mut rng = Lcg(5);
    let rows: Vec<Vec<u16>> = (0..3)
        .map(|_| (0..64).map(|_| rng.next() & 1023).collect())
        .collect();
    for at in levels() {
        for n in [8, 16, 32, 64] {
            let (s, a, b) = (&rows[0][..n], &rows[1][..n], &rows[2][..n]);
            let start = Instant::now();
            let mut total = 0u64;
            for _ in 0..2_000_000 {
                total += u64::from(sad(at, std::hint::black_box(s), std::hint::black_box(a)));
            }
            let whole = start.elapsed().as_nanos() / 20_000;
            let start = Instant::now();
            for _ in 0..2_000_000 {
                total += u64::from(sad_mean(at, std::hint::black_box(s), a, b));
            }
            let half = start.elapsed().as_nanos() / 20_000;
            println!("{at:?}: a row of {n}: {whole} and {half} hundredths of a ns ({total})");
        }
    }
}

#[test]
fn a_block_sums_its_rows_and_stops_at_its_bound() {
    use super::{LOOK, Pair, sad_block, sad_block_twin};
    let mut rng = Lcg(9);
    for n in [1, 4, 7, 8, 16, 33, 64] {
        let (sa, sb) = (n + 3, n + 9);
        let a: Vec<u16> = (0..sa * (n + 1) + 1).map(|_| rng.next() & 1023).collect();
        let b: Vec<u16> = (0..sb * (n + 1) + 1).map(|_| rng.next() & 1023).collect();
        for mean_with in [None, Some(1), Some(sb), Some(sb + 1)] {
            let pair = Pair {
                block: (&a, sa),
                against: (&b, sb),
                mean_with,
                n,
            };
            // The rows one by one, as the twins of a row sum them.
            let row = |i: usize| {
                let (s, r) = (&a[i * sa..i * sa + n], &b[i * sb..i * sb + n]);
                u64::from(match mean_with {
                    Some(after) => sad_mean_twin(s, r, &b[i * sb + after..i * sb + after + n]),
                    None => sad_twin(s, r),
                })
            };
            let whole: u64 = (0..n).map(row).sum();
            assert_eq!(sad_block_twin(&pair, u64::MAX), whole);
            for stop in [0, 1, whole / 3, whole, whole + 1, u64::MAX] {
                // The first sum, looked at every few rows, that reaches the bound.
                let mut stopped = 0;
                for i in 0..n {
                    stopped += row(i);
                    if i % LOOK == LOOK - 1 && stopped >= stop {
                        break;
                    }
                }
                for at in levels() {
                    assert_eq!(sad_block(at, &pair, stop), stopped, "{n} {stop} {at:?}");
                }
            }
        }
        // A plane that ends before the block's last row gives the rows it holds.
        let short = Pair {
            block: (&a, sa),
            against: (&b[..sb * n.saturating_sub(1)], sb),
            mean_with: None,
            n,
        };
        for at in levels() {
            assert_eq!(
                sad_block(at, &short, u64::MAX),
                sad_block_twin(&short, u64::MAX)
            );
        }
    }
}

#[test]
fn blocks_of_any_size_and_depth_sum_as_their_twin_does() {
    use super::{LOOK, Pair, sad_block, sad_block_narrow, sad_block_twin};
    // Samples of 8, 10 and 16 bits, the extremes among them: rows of every length up to
    // past two registers of bytes, against the plane itself and against its means, to
    // every bound; those of 8 bits also as bytes are summed.
    let mut rng = Lcg(21);
    // Miri takes minutes a size: there, three of the sizes with code of their own and one
    // without.
    let sizes: &[usize] = if cfg!(miri) {
        &[8, 9, 16, 32]
    } else {
        &[1, 4, 7, 8, 9, 15, 16, 17, 24, 31, 32, 33, 64]
    };
    // Rows further apart than they are long, then rows end to end.
    let cases = sizes
        .iter()
        .flat_map(|&n| [(n, (3, 9)), (n, (0, 0))])
        .flat_map(|(n, apart)| [255u16, 1023, u16::MAX].map(|max| (n, apart, max)));
    for (n, apart, max) in cases {
        let (sa, sb) = (n + apart.0, n + apart.1);
        let mut sample = |_| match rng.next() % 8 {
            0 => max,
            1 => 0,
            _ => rng.next() & max,
        };
        let a: Vec<u16> = (0..sa * (n + 1) + 1).map(&mut sample).collect();
        let b: Vec<u16> = (0..sb * (n + 1) + 1).map(&mut sample).collect();
        let sums = |pair: &Pair<'_>, stop: u64, at| {
            let narrow = (max == 255).then(|| sad_block_narrow(at, pair, stop));
            (sad_block(at, pair, stop), narrow)
        };
        for mean_with in [None, Some(1), Some(sb), Some(sb + 1)] {
            let pair = Pair {
                block: (&a, sa),
                against: (&b, sb),
                mean_with,
                n,
            };
            let whole = sad_block_twin(&pair, u64::MAX);
            let looks = n.div_ceil(LOOK) as u64;
            let stops = (0..=looks).map(|k| whole * k / looks);
            for stop in stops.chain([0, 1, whole + 1, u64::MAX]) {
                let twin = sad_block_twin(&pair, stop);
                for at in levels() {
                    let (wide, narrow) = sums(&pair, stop, at);
                    assert_eq!(wide, twin, "{n} {max} {mean_with:?} {stop} {at:?}");
                    assert_eq!(
                        narrow.unwrap_or(twin),
                        twin,
                        "{n} {mean_with:?} {stop} {at:?}"
                    );
                }
            }
        }
        // A plane that ends before the block's last row gives the rows it holds.
        let short = Pair {
            block: (&a, sa),
            against: (&b[..sb * n.saturating_sub(1)], sb),
            mean_with: None,
            n,
        };
        let twin = sad_block_twin(&short, u64::MAX);
        for at in levels() {
            let (wide, narrow) = sums(&short, u64::MAX, at);
            assert_eq!(
                (wide, narrow.unwrap_or(twin)),
                (twin, twin),
                "{n} {max} {at:?}"
            );
        }
    }
    if cfg!(miri) {
        return;
    }
    // The largest sums a block has: 64 × 64 differences of 255, and of 65,535.
    let (zeros, bytes) = (vec![0u16; 64 * 64], vec![255u16; 64 * 65 + 1]);
    let words = vec![u16::MAX; 64 * 65 + 1];
    for mean_with in [None, Some(1), Some(64)] {
        let pair = |against| Pair {
            block: (&zeros, 64),
            against: (against, 64),
            mean_with,
            n: 64,
        };
        for at in levels() {
            assert_eq!(sad_block_narrow(at, &pair(&bytes), u64::MAX), 64 * 64 * 255);
            assert_eq!(sad_block(at, &pair(&bytes), u64::MAX), 64 * 64 * 255);
            assert_eq!(sad_block(at, &pair(&words), u64::MAX), 64 * 64 * 65_535);
        }
    }
}

#[test]
fn blocks_of_any_samples_sum_the_same_with_the_wider_instructions_left_alone() {
    use super::{Pair, sad_block, sad_block_twin};
    use crate::simd::narrowly;
    // On a processor with AVX2 the levels reach its code for blocks 16 wide and more; held
    // to SSE4.1, the same blocks go through that code too. Samples of all 16 bits.
    let mut rng = Lcg(404);
    for n in [8, 16, 32, 64] {
        for round in 0..12 {
            let (sa, sb) = (n + round % 3, n + 5);
            let mask = if round % 2 == 0 { 0xffff } else { 1023 };
            let a: Vec<u16> = (0..sa * (n + 1) + 1).map(|_| rng.next() & mask).collect();
            let b: Vec<u16> = (0..sb * (n + 1) + 1).map(|_| rng.next() & mask).collect();
            for mean_with in [None, Some(1), Some(sb)] {
                let pair = Pair {
                    block: (&a, sa),
                    against: (&b, sb),
                    mean_with,
                    n,
                };
                let whole = sad_block_twin(&pair, u64::MAX);
                for stop in [whole / 2, u64::MAX] {
                    let twin = sad_block_twin(&pair, stop);
                    for at in levels() {
                        assert_eq!(sad_block(at, &pair, stop), twin, "{n} {at:?}");
                        let narrow = narrowly(|| sad_block(at, &pair, stop));
                        assert_eq!(narrow, twin, "{n} {at:?} narrowly");
                    }
                }
            }
        }
    }
}
