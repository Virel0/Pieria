use super::*;
use crate::cabac::{Contexts, Counter};
use crate::tables::contexts::CONTEXTS;

/// A counter that takes each bin as it comes, as the coder does.
struct InOrder(Counter);

impl Bins for InOrder {
    fn decision(&mut self, at: usize, bin: bool) {
        self.0.decision(at, bin);
    }

    fn bypass(&mut self, bin: bool) {
        self.0.bypass(bin);
    }

    fn bypass_bits(&mut self, value: u32, n: u32) {
        assert!(n <= 16 && value >> n == 0, "{n} bits of {value}");
        self.0.bypass_bits(value, n);
    }
}

#[test]
fn bits_counted_a_context_at_a_time_are_those_of_the_bins_in_order() {
    let mut state = 71u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 8
    };
    for round in 0..if cfg!(miri) { 40 } else { 6000 } {
        let log2 = 2 + next() % 4;
        let n = 1usize << log2;
        // Few levels or many, small or up to the largest, some blocks' only near the corner.
        let (one_in, corner) = ([1, 2, 5, 40][round % 4], 1 + next() as usize % n);
        let most = [1, 2, 4, 300, 32767][round / 4 % 5];
        let hide = next() % 2 == 0;
        let mut levels = vec![0i16; n * n];
        for (i, level) in levels.iter_mut().enumerate() {
            if i % n < corner && i / n < corner && next() % one_in == 0 {
                let size = (1 + next() % most) as i16;
                // Levels whose hidden signs are right: even and over zero.
                *level = match next() % 2 {
                    _ if hide => (size | 1) - 1,
                    0 => size,
                    _ => -size,
                };
            }
        }
        if levels.iter().all(|&l| l == 0) {
            levels[0] = 2;
        }
        let block = Block {
            levels: &levels,
            log2,
            chroma: next() % 2 == 0,
            scan: if next() % 2 == 0 { 0 } else { round % 3 },
            hide,
        };
        // Any states, the last of which stands for the end of a slice.
        let contexts: Contexts = [(); CONTEXTS].map(|()| (next() % 126) as u8);
        let mut grouped = Counter::new(contexts);
        let mut in_order = InOrder(Counter::new(contexts));
        residual(&mut grouped, &block);
        residual(&mut in_order, &block);
        assert_eq!(grouped.bits, in_order.0.bits, "{block:?}");
        assert_eq!(grouped.contexts, in_order.0.contexts, "{block:?}");
    }
}
