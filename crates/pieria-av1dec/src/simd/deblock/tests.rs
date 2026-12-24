//! The loop filter's lanes against the twin's.

use super::with_twin;
use crate::simd::tests::Random;

#[test]
fn eight_places_filtered_are_the_twin_s() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    let mut used = [[0; 3]; 4];
    for round in 0..rounds {
        let depth = [8, 10][round & 1];
        let most = (1 << depth) - 1;
        let spread = [2, 5, 24, 1 << depth][random.below(4) as usize];
        let from = random.below(u64::from(most) + 1) as u16;
        // The two sides of the edge a step apart.
        let step = random.below(24) as u16;
        let mut line = 0;
        let lines = [(); 14].map(|()| {
            line += 1;
            let from = if line > 7 { from + step } else { from };
            [(); 8].map(|()| (from + random.below(spread) as u16).min(most))
        });
        let limits =
            [64, 200, 16].map(|most| [(); 8].map(|()| (random.below(most) as u16) << (depth - 8)));
        for (used, len) in used.iter_mut().zip([4, 6, 8, 16]) {
            let [got, want] = with_twin(&lines, limits, len, depth);
            assert_eq!(
                got, want,
                "{len} samples, {depth} bits: {lines:?} {limits:?}"
            );
            for (n, here) in used.iter_mut().zip(got.2) {
                *n += usize::from(here);
            }
        }
    }
    if !cfg!(miri) {
        let [four, six, eight, all] = used;
        let reached = [four[0], six[0], six[1], eight[1], all[1], all[2]];
        assert!(reached.iter().all(|&n| n > 100), "{used:?}");
    }
}
