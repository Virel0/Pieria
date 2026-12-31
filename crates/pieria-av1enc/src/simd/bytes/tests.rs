use super::{Pair, sad, sad_twin};
use crate::simd::levels;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u8 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as u8
    }
}

/// [`sad`] with every way the processor has.
fn each(pair: &Pair<'_>, stop: u64) -> Vec<u64> {
    let all = levels().into_iter().map(|at| sad(at, pair, stop));
    #[cfg(target_arch = "x86_64")]
    let all = all.chain(
        levels()
            .into_iter()
            .map(|at| super::sad_narrow(at, pair, stop)),
    );
    all.collect()
}

#[test]
fn block_sums_of_bytes_equal_the_twins() {
    let mut rng = Lcg(5);
    for n in [4, 8, 12, 16, 32, 64] {
        for (apart, stride) in [(n, n), (n + 3, n + 9), (64, 80)] {
            if apart < n {
                continue;
            }
            let mut bytes = |len: usize, full: bool| -> Vec<u8> {
                (0..len)
                    .map(|_| if full { 255 } else { rng.next() })
                    .collect()
            };
            for full in [false, true] {
                let block = bytes(apart * n, false);
                let against = bytes(stride * (n + 1) + 1, full);
                let zeros = vec![0u8; apart * n];
                for block in [&block, &zeros] {
                    for mean_with in [None, Some(1), Some(stride), Some(stride + 1)] {
                        for stop in [0, 1, 300, 5000, u64::MAX] {
                            let pair = Pair {
                                block: (block, apart),
                                against: (&against, stride),
                                mean_with,
                                n,
                            };
                            let twin = sad_twin(&pair, stop);
                            for got in each(&pair, stop) {
                                assert_eq!(got, twin, "{n} {apart} {stride} {mean_with:?} {stop}");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_mean_of_bytes_rounds_up_and_the_largest_sum_is_whole() {
    // (3 + 4) / 2 rounds up to 4, and 64 rows of 64 differences of 255 are 1,044,480.
    let (block, a) = ([4u8; 64], [[3u8; 8], [4u8; 8]].concat().repeat(5));
    let pair = Pair {
        block: (&block, 8),
        against: (&a, 8),
        mean_with: Some(8),
        n: 8,
    };
    let (zeros, full) = (vec![0u8; 64 * 64], vec![255u8; 64 * 65]);
    let far = Pair {
        block: (&zeros, 64),
        against: (&full, 64),
        mean_with: Some(64),
        n: 64,
    };
    assert_eq!(sad_twin(&pair, u64::MAX), 0);
    assert_eq!(sad_twin(&far, u64::MAX), 255 * 64 * 64);
    for (got, wide) in each(&pair, u64::MAX).into_iter().zip(each(&far, u64::MAX)) {
        assert_eq!((got, wide), (0, 255 * 64 * 64));
    }
}

#[test]
fn a_side_that_ends_early_ends_the_sum() {
    // Sixteen rows asked for, where the block holds ten and the other side twelve.
    let (block, against) = (vec![9u8; 16 * 10], vec![1u8; 20 * 11 + 16]);
    for (rows, block) in [(10, &block[..]), (12, &[9u8; 16 * 16][..])] {
        let pair = Pair {
            block: (block, 16),
            against: (&against, 20),
            mean_with: None,
            n: 16,
        };
        assert_eq!(sad_twin(&pair, u64::MAX), 8 * 16 * rows);
        for got in each(&pair, u64::MAX) {
            assert_eq!(got, 8 * 16 * rows);
        }
    }
}

#[test]
fn held_rows_are_those_of_the_slice_and_none_past_it() {
    use super::Held;
    let bytes: Vec<u8> = (0..=255).collect();
    // Five rows of 16 bytes every 20: the last ends at byte 96.
    let held = Held::<16>::new(&bytes[..96], 20, 5).unwrap();
    for i in 0..5 {
        assert_eq!(held.row(i)[..], bytes[i * 20..i * 20 + 16]);
    }
    // A row past the last is the last.
    assert_eq!(held.row(5), held.row(4));
    assert_eq!(held.row(usize::MAX), held.row(4));
    // One byte short, no rows, or sizes past any slice: none.
    assert!(Held::<16>::new(&bytes[..95], 20, 5).is_none());
    assert!(Held::<16>::new(&bytes, 20, 0).is_none());
    assert!(Held::<16>::new(&bytes, usize::MAX, 3).is_none());
    assert!(Held::<16>::new(&bytes, 1, usize::MAX).is_none());
    assert!(Held::<8>::new(&bytes[..8], 0, 9).is_some());
    assert!(Held::<8>::new(&bytes[..7], 0, 1).is_none());
}
