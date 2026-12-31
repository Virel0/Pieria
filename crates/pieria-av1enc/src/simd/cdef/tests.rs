use super::{Block, Tap, filter_block, filter_block_twin};
use crate::simd::levels;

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

/// A window of 12 rows of `stride` samples of at most `max`, and taps as a filter makes
/// them: places up to 2 samples from the block's, each way, weights that add up to 24 at
/// most, strengths up to `strength`, and shifts up to 8.
fn case(rng: &mut Lcg, stride: usize, max: u64, strength: u64) -> (Vec<u16>, Vec<Tap>) {
    let window = (0..12 * stride)
        .map(|_| rng.below(max + 1) as u16)
        .collect();
    let count = rng.below(13) as usize;
    let taps = (0..count)
        .map(|_| {
            let (dy, dx) = (rng.below(5) as usize, rng.below(5) as usize);
            let weight = [1, 2, 2, 3, 4][rng.below(5) as usize];
            let strength = 1 + rng.below(strength) as i16;
            // Shifts of 0 to 8: the most is 10-bit luma's, damping 6 and 2 with strength 1.
            (dy * stride + dx, weight, strength, rng.below(9) as u32)
        })
        .collect();
    (window, taps)
}

#[test]
fn blocks_are_filtered_as_the_twin_filters_them() {
    let mut rng = Lcg(21);
    // Fewer rounds under Miri, which runs them some hundred times slower.
    for round in 0..if cfg!(miri) { 40 } else { 4000 } {
        let stride = 12 + rng.below(6) as usize;
        // Samples of 8 and 10 bits with the strengths their filters reach, and the edges.
        let (max, strength) = [(255, 15), (1023, 60), (1023, 1), (0, 60)][round % 4];
        let (window, taps) = case(&mut rng, stride, max, strength);
        for n in [4, 8] {
            let block = Block {
                window: &window,
                stride,
                own: 2 * stride + 2,
                n,
            };
            let mut twin = [[7u16; 8]; 8];
            filter_block_twin(&block, &taps, &mut twin);
            for at in levels() {
                let mut out = [[7u16; 8]; 8];
                assert!(filter_block(at, &block, &taps, &mut out));
                assert_eq!(out, twin, "{n} {at:?} {taps:?}");
            }
            // Only the block's samples are written.
            assert!(twin.iter().skip(n).all(|line| line == &[7; 8]));
            assert!(twin.iter().all(|line| line[n..].iter().all(|&s| s == 7)));
        }
    }
}

#[test]
fn a_sample_moves_toward_its_neighbours_by_the_constrained_differences() {
    // The block's samples are 100 but one, two columns right of the first.
    let stride = 16;
    let own = 2 * stride + 2;
    let block = |window| Block {
        window,
        stride,
        own,
        n: 8,
    };
    let with = |value: u16| {
        let mut window = vec![100u16; 12 * stride];
        window[own + 2] = value;
        window
    };
    let (three, eight) = (with(103), with(108));
    for at in levels() {
        let mut out = [[0u16; 8]; 8];
        // A neighbour 3 above the sample, weight 4, strength 6: 4 · min(3, 6 - 3) = 12, and
        // (8 + 12) >> 4 = 1.
        assert!(filter_block(
            at,
            &block(&three),
            &[(own + 2, 4, 6, 0)],
            &mut out
        ));
        assert_eq!(out[0][0], 101, "{at:?}");
        // The neighbour itself sees 100 two columns right: -12, and (8 - 12 - 1) >> 4 = -1.
        assert_eq!(out[0][2], 102, "{at:?}");
        assert_eq!(out[0][1], 100);
        // A difference of 8 is past a strength of 6 and moves nothing.
        assert!(filter_block(
            at,
            &block(&eight),
            &[(own + 2, 4, 6, 0)],
            &mut out
        ));
        assert_eq!((out[0][0], out[0][2]), (100, 108), "{at:?}");
        // Shifted by 2 it takes 2 from the strength: 4 · min(8, 4) = 16, 1 again; and from
        // the neighbour (8 - 16 - 1) >> 4 = -1.
        assert!(filter_block(
            at,
            &block(&eight),
            &[(own + 2, 4, 6, 2)],
            &mut out
        ));
        assert_eq!((out[0][0], out[0][2]), (101, 107), "{at:?}");
    }
}

#[test]
fn a_block_the_window_does_not_hold_is_left_alone() {
    let stride = 16;
    let window = vec![50u16; 12 * stride];
    let own = 2 * stride + 2;
    for at in levels() {
        let mut out = [[9u16; 8]; 8];
        let short = Block {
            window: &window[..own + 7 * stride + 7],
            stride,
            own,
            n: 8,
        };
        assert!(!filter_block(at, &short, &[], &mut out));
        let whole = Block {
            window: &window,
            ..short
        };
        // A neighbour past the window's end, and a block larger than the filter's.
        assert!(!filter_block(
            at,
            &whole,
            &[(5 * stride, 2, 3, 0)],
            &mut out
        ));
        assert!(!filter_block(at, &Block { n: 16, ..whole }, &[], &mut out));
        assert_eq!(out, [[9; 8]; 8]);
        assert!(filter_block(
            at,
            &whole,
            &[(4 * stride + 4, 2, 3, 0)],
            &mut out
        ));
        assert_eq!(out, [[50; 8]; 8]);
    }
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc simd::cdef -- --ignored"]
fn time_a_block() {
    use std::time::Instant;
    let mut rng = Lcg(2);
    let stride = 64;
    let window: Vec<u16> = (0..12 * stride).map(|_| rng.below(256) as u16).collect();
    let own = 2 * stride + 2;
    // Twelve taps, as a luma block with both strengths has.
    let taps: Vec<Tap> = (0..12)
        .map(|k| ((k % 5) * stride + (k * 7) % 5, 2, 4 + k as i16, 2))
        .collect();
    let block = Block {
        window: &window,
        stride,
        own,
        n: 8,
    };
    for at in levels() {
        let mut out = [[0u16; 8]; 8];
        let start = Instant::now();
        for _ in 0..1_000_000 {
            filter_block(at, std::hint::black_box(&block), &taps, &mut out);
        }
        let each = start.elapsed().as_nanos() / 1_000_000;
        println!(
            "{at:?}: a block of 8 × 8 with 12 taps {each} ns ({})",
            out[3][3]
        );
    }
}

#[test]
fn neighbours_marked_gone_count_as_the_sample_itself_on_every_path() {
    use super::{GONE, filter_block_edged, filter_block_edged_twin};
    let mut rng = Lcg(77);
    for round in 0..if cfg!(miri) { 40 } else { 4000 } {
        let stride = 12 + rng.below(6) as usize;
        let (max, strength) = [(255, 15), (1023, 60), (1023, 1), (0, 60)][round % 4];
        let (whole, taps) = case(&mut rng, stride, max, strength);
        for n in [4, 8] {
            let mut window = whole.clone();
            fn of(window: &[u16], stride: usize, n: usize) -> Block<'_> {
                Block {
                    window,
                    stride,
                    own: 2 * stride + 2,
                    n,
                }
            }
            // With nothing gone, the edged filter is the plain one.
            let (mut plain, mut twin) = ([[7u16; 8]; 8], [[7u16; 8]; 8]);
            filter_block_twin(&of(&window, stride, n), &taps, &mut plain);
            filter_block_edged_twin(&of(&window, stride, n), &taps, &mut twin);
            assert_eq!(twin, plain);
            // Rows above, columns left or whatever lies outside the block gone, as at a
            // frame's edges, and a few places more.
            let inside = |at: usize| {
                (2..2 + n).contains(&(at / stride)) && (2..2 + n).contains(&(at % stride))
            };
            let edge = rng.below(5);
            for (at, sample) in window.iter_mut().enumerate() {
                let (y, x) = (at / stride, at % stride);
                let out = match edge {
                    0 => y < 2,
                    1 => x < 2,
                    2 => y >= 2 + n || x >= 2 + n,
                    3 => true,
                    _ => rng.below(7) == 0,
                };
                if out && !inside(at) {
                    *sample = GONE;
                }
            }
            let mut twin = [[7u16; 8]; 8];
            filter_block_edged_twin(&of(&window, stride, n), &taps, &mut twin);
            for at in levels() {
                let mut out = [[7u16; 8]; 8];
                assert!(filter_block_edged(
                    at,
                    &of(&window, stride, n),
                    &taps,
                    &mut out
                ));
                assert_eq!(out, twin, "{n} {at:?} {edge} {taps:?}");
            }
        }
    }
}
