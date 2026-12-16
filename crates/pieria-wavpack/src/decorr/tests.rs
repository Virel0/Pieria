use super::*;

#[test]
fn weights_scale_by_1024ths_rounded_and_wrap() {
    assert_eq!(apply(1024, 1000), 1000);
    assert_eq!(apply(512, 3), 2);
    assert_eq!(apply(-512, 3), -1);
    assert_eq!(apply(1024, i32::MIN), i32::MIN);
    assert_eq!(apply(2048, i32::MAX), -2);
}

#[test]
fn term_17_predicts_a_straight_line() {
    let pass = Pass {
        term: 17,
        delta: 0,
        weight: [1024, 0],
        samples: [[20, 10, 0, 0, 0, 0, 0, 0], [0; 8]],
    };
    let mut x = [0, 0, 0];
    own(&mut x, 1, 0, &pass, 0);
    assert_eq!(x, [30, 40, 50]);
}

#[test]
fn cross_terms_keep_their_weights_within_1024() {
    let pass = Pass {
        term: -3,
        delta: 7,
        weight: [1020, 1020],
        samples: [[5, 0, 0, 0, 0, 0, 0, 0], [5, 0, 0, 0, 0, 0, 0, 0]],
    };
    let mut x = [1, 1, 1, 1];
    cross(&mut x, &pass);
    // 1 + 5 on both channels, then 1 + the other's 6 at the clipped weight.
    assert_eq!(x, [6, 6, 7, 7]);
}

#[test]
fn only_the_terms_ffmpeg_decodes_as_the_observations_say_are_valid() {
    for t in [1, 8, 17, 18] {
        assert!(valid(t, false) && valid(t, true));
    }
    for t in [-1, -3] {
        assert!(valid(t, true) && !valid(t, false));
    }
    for t in [-4, 0, 9, 16, 19, 26] {
        assert!(!valid(t, true));
    }
}

/// The passes one at a time and a channel at a time, from the observations' formulas.
fn one_at_a_time(out: &mut [i32], passes: &[Pass]) {
    for pass in passes {
        if pass.term < 0 {
            cross(out, pass);
            continue;
        }
        for c in 0..2 {
            let mut history: Vec<i32> = match pass.term {
                17 | 18 => vec![pass.samples[c][1], pass.samples[c][0]],
                t => pass.samples[c][..t as usize].to_vec(),
            };
            let mut weight = pass.weight[c];
            for slot in out.iter_mut().skip(c).step_by(2) {
                let n = history.len();
                let prediction = match pass.term {
                    17 => history[n - 1].wrapping_mul(2).wrapping_sub(history[n - 2]),
                    18 => history[n - 1].wrapping_mul(3).wrapping_sub(history[n - 2]) >> 1,
                    t => history[n - t as usize],
                };
                let residual = *slot;
                *slot = residual.wrapping_add(apply(weight, prediction));
                if prediction != 0 && residual != 0 {
                    weight = if (prediction ^ residual) < 0 {
                        weight.wrapping_sub(pass.delta)
                    } else {
                        weight.wrapping_add(pass.delta)
                    };
                }
                history.push(*slot);
            }
        }
    }
}

/// A small xorshift generator, so that the test needs no crate.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// Mostly small, sometimes the extremes, so that sums wrap.
    fn sample(&mut self) -> i32 {
        match self.below(8) {
            0 => i32::MAX,
            1 => i32::MIN,
            _ => (self.next() as i32) >> self.below(31),
        }
    }
}

#[test]
fn passes_run_together_as_they_run_one_at_a_time() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let terms = [1, 2, 3, 4, 5, 6, 7, 8, 17, 18, -1, -2, -3];
    for round in 0..400 {
        let count = random.below(17) as usize;
        let passes: Vec<Pass> = (0..count)
            .map(|_| Pass {
                term: terms[random.below(terms.len() as u64) as usize],
                delta: random.below(8) as i32,
                weight: [0; 2].map(|_| random.below(2049) as i32 - 1024),
                samples: [0; 2].map(|_| std::array::from_fn(|_| random.sample())),
            })
            .collect();
        let frames = random.below(40) as usize;
        let residuals: Vec<i32> = (0..frames * 2)
            .map(|_| (random.next() as i32) >> random.below(32))
            .collect();
        let (mut together, mut apart) = (residuals.clone(), residuals);
        run(&mut together, &passes, true);
        one_at_a_time(&mut apart, &passes);
        assert_eq!(together, apart, "round {round}");
    }
}

#[test]
fn passes_with_a_correction_give_the_same_lossy_samples_and_exact_ones_without_cross_terms() {
    // With a correction the lossy samples are run's; where no pass predicts from the other
    // channel's sample of the same frame, each rest comes through as it went in.
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let terms = [1, 2, 3, 4, 5, 6, 7, 8, 17, 18, -1, -2, -3];
    for round in 0..400 {
        let count = random.below(17) as usize;
        let passes: Vec<Pass> = (0..count)
            .map(|_| Pass {
                term: terms[random.below(terms.len() as u64) as usize],
                delta: random.below(8) as i32,
                weight: [0; 2].map(|_| random.below(2049) as i32 - 1024),
                samples: [0; 2].map(|_| std::array::from_fn(|_| random.sample())),
            })
            .collect();
        let frames = random.below(40) as usize;
        let residuals: Vec<i32> = (0..frames * 2)
            .map(|_| (random.next() as i32) >> random.below(32))
            .collect();
        let rests: Vec<i32> = (0..frames * 2)
            .map(|_| random.below(9) as i32 - 4)
            .collect();
        let (mut lossy, mut corrected, mut after) = (residuals.clone(), residuals, rests.clone());
        run(&mut lossy, &passes, true);
        run_corrected(&mut corrected, &mut after, &passes, true);
        assert_eq!(corrected, lossy, "round {round}");
        if !passes.iter().any(|p| matches!(p.term, -1 | -2)) {
            assert_eq!(after, rests, "round {round}");
        }
    }
}
