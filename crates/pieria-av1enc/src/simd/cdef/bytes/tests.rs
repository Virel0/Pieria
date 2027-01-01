use super::{Block, N, filter_block, filter_block_twin, narrow};
use crate::simd::cdef::{self, Tap};
use crate::simd::{levels, narrowly};

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// A window of 12 rows of `stride` bytes, any or only the two ends, and taps as a filter
/// makes them, or with any weights and strengths if `any`.
fn case(rng: &mut Lcg, stride: usize, ends: bool, any: bool) -> (Vec<u8>, Vec<Tap>) {
    let window = (0..12 * stride)
        .map(|_| match ends {
            true => 255 * rng.below(2) as u8,
            false => rng.below(256) as u8,
        })
        .collect();
    let count = rng.below(13) as usize;
    let taps = (0..count)
        .map(|k| {
            let (dy, dx) = (rng.below(5) as usize, rng.below(5) as usize);
            let (weight, strength) = match (any, k < 4) {
                (true, _) => (rng.below(6) as i16, rng.below(140) as i16),
                // Four primary taps of up to 15 and eight secondary ones of up to 4.
                (false, true) => ([4, 2, 3, 3][k], 1 + rng.below(15) as i16),
                (false, false) => ([2, 1][k % 2], [1, 2, 4][rng.below(3) as usize]),
            };
            (dy * stride + dx, weight, strength, rng.below(9) as u32)
        })
        .collect();
    (window, taps)
}

#[test]
fn blocks_of_bytes_are_filtered_as_the_twin_and_as_samples_of_16_bits_are() {
    let mut rng = Lcg(77);
    let (mut taken, mut left) = (0, 0);
    // Fewer rounds under Miri, which runs them some hundred times slower.
    for round in 0..if cfg!(miri) { 60 } else { 6000 } {
        let stride = 12 + rng.below(6) as usize;
        let (window, taps) = case(&mut rng, stride, round % 3 == 0, round % 5 == 4);
        let block = Block {
            window: &window,
            stride,
            own: 2 * stride + 2,
        };
        let mut twin = [[7u8; N]; N];
        filter_block_twin(&block, &taps, &mut twin);
        for at in levels() {
            let mut out = [[9u8; N]; N];
            assert!(filter_block(at, &block, &taps, &mut out));
            assert_eq!(out, twin, "{at:?} {taps:?}");
        }
        match narrow(&taps) {
            true => taken += 1,
            false => left += 1,
        }
        // The same samples in 16 bits, where the taps are a filter's.
        if round % 5 != 4 {
            let wide: Vec<u16> = window.iter().map(|&s| u16::from(s)).collect();
            let block = cdef::Block {
                window: &wide,
                stride,
                own: 2 * stride + 2,
                n: N,
            };
            let mut out = [[0u16; 8]; 8];
            cdef::filter_block_twin(&block, &taps, &mut out);
            assert_eq!(out.map(|row| row.map(|s| s as u8)), twin);
        }
    }
    assert!(cfg!(miri) || (taken > 4000 && left > 500), "{taken} {left}");
}

#[test]
fn the_largest_shares_a_byte_holds_are_filtered_as_the_twin_filters_them() {
    // Every neighbour as far from its sample as can be, each way, at the bound the vector
    // code takes: strengths of one weight adding up to 127, and to 128, which it leaves.
    for (strengths, fits) in [
        ([60i16, 67, 0], true),
        ([64, 64, 0], false),
        ([127, 0, 0], true),
    ] {
        for (own, others) in [(0u8, 255u8), (255, 0), (128, 0)] {
            let stride = 12;
            let mut window = vec![others; 12 * stride];
            for y in 2..10 {
                window[y * stride + 2..y * stride + 10].fill(own);
            }
            let taps: Vec<Tap> = strengths
                .iter()
                .filter(|&&s| s > 0)
                .enumerate()
                .map(|(k, &s)| (k * 2 * stride, 3, s, 0))
                .collect();
            assert_eq!(narrow(&taps), fits);
            let block = Block {
                window: &window,
                stride,
                own: 2 * stride + 2,
            };
            let mut twin = [[0u8; N]; N];
            filter_block_twin(&block, &taps, &mut twin);
            for at in levels() {
                let mut out = [[1u8; N]; N];
                assert!(filter_block(at, &block, &taps, &mut out));
                assert_eq!(out, twin, "{strengths:?} {own} {at:?}");
            }
        }
    }
}

#[test]
fn a_window_that_lacks_a_row_is_left_alone() {
    let window = vec![9u8; 12 * 12 - 3];
    let taps: [Tap; 1] = [(4 * 12 + 4, 2, 3, 1)];
    let block = Block {
        window: &window,
        stride: 12,
        own: 2 * 12 + 2,
    };
    for at in levels() {
        let mut out = [[5u8; N]; N];
        assert!(!filter_block(at, &block, &taps, &mut out));
        assert_eq!(out, [[5; N]; N]);
    }
}

#[test]
fn blocks_are_filtered_the_same_with_the_wider_instructions_left_alone() {
    // On a processor with AVX2 the levels reach its code; held to SSE4.1, the same blocks
    // go through that code too.
    let mut rng = Lcg(1234);
    for round in 0..if cfg!(miri) { 30 } else { 3000 } {
        let stride = 12 + rng.below(6) as usize;
        let (window, taps) = case(&mut rng, stride, round % 3 == 0, round % 5 == 4);
        let block = Block {
            window: &window,
            stride,
            own: 2 * stride + 2,
        };
        let mut twin = [[7u8; N]; N];
        filter_block_twin(&block, &taps, &mut twin);
        for at in levels() {
            let mut out = [[9u8; N]; N];
            assert!(narrowly(|| filter_block(at, &block, &taps, &mut out)));
            assert_eq!(out, twin, "{at:?} {taps:?}");
        }
    }
}
