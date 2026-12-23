use super::{Rule, levels, levels_twin};
use crate::simd::levels as sets;

/// Numbers from a fixed seed, 0 to `below - 1`.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }
}

/// Rules over the range of the encoder's steps, with nothing, a little and much to be worth.
fn rules() -> Vec<Rule> {
    let mut out = Vec::new();
    for step in [2.0, 4.0, 7.5, 61.0, 914.0, 7312.0] {
        for worth in [0.0, 0.1, 0.35, 5.0] {
            out.push(Rule {
                step,
                round: 0.42,
                most: ((1 << 17) as f64 / step) as i32,
                gain: 0.125,
                worth: worth * step * step / 64.0,
            });
        }
    }
    out
}

fn agree(coefficients: &[f64], rule: &Rule) {
    let mut twin = vec![7; coefficients.len()];
    levels_twin(coefficients, rule, &mut twin);
    for at in sets() {
        let mut out = vec![-7; coefficients.len()];
        levels(at, coefficients, rule, &mut out);
        for ((l, t), x) in out.iter().zip(&twin).zip(coefficients) {
            assert_eq!(l, t, "{x} by {rule:?} {at:?}");
        }
    }
}

#[test]
fn coefficients_of_every_size_equal_the_twins() {
    let mut rng = Lcg(3);
    let count = if cfg!(miri) { 64 } else { 4096 };
    for rule in rules() {
        // From mostly nothing to past the levels the vector code trusts itself with.
        for reach in [0.5, 1.5, 4.0, 60.0, 3000.0, 1e7] {
            let mut one = || {
                let share = rng.next(1 << 30) as f64 / f64::from(1 << 29) - 1.0;
                share * reach * rule.step
            };
            let coefficients: Vec<f64> = (0..count + 3).map(|_| one()).collect();
            agree(&coefficients, &rule);
        }
    }
}

#[test]
fn coefficients_at_an_edge_between_two_levels_equal_the_twins() {
    for rule in rules() {
        let edges = (1..=12)
            .chain([100, 1023, 1024, 1025, 40_000])
            .map(|level| (f64::from(level) - rule.round) * rule.step)
            .chain([rule.kept_from()]);
        for edge in edges {
            let mut coefficients = vec![0.0, -0.0, 1e300, -1e300];
            for part in [
                0.0, 1e-16, 3e-16, 1e-12, 1e-7, 2e-6, 1.5e-5, 1.6e-5, 1e-4, 1e-3,
            ] {
                for x in [edge * (1.0 + part), edge * (1.0 - part)] {
                    // Alone among nothing, so that no neighbour sends it to the rule.
                    coefficients.extend([x, 0.0, 0.0, 0.0, 0.0, -x, 0.0, 0.0]);
                }
            }
            agree(&coefficients, &rule);
        }
    }
}

#[test]
fn a_level_of_one_is_kept_from_where_it_is_worth_its_bits() {
    for rule in rules() {
        let edge = rule.kept_from();
        assert!(rule.saved(edge * (1.0 + 1e-9)) >= rule.worth, "{rule:?}");
        assert!(rule.saved(edge * (1.0 - 1e-9)) < rule.worth, "{rule:?}");
    }
}

#[test]
fn as_many_levels_are_made_as_the_shorter_holds() {
    let rule = rules()[0];
    for at in sets() {
        let mut out = [9; 6];
        levels(at, &[100.0; 5], &rule, &mut out);
        assert_eq!(out, [50, 50, 50, 50, 50, 9]);
        let mut out = [9; 3];
        levels(at, &[100.0; 5], &rule, &mut out);
        assert_eq!(out, [50, 50, 50]);
    }
}

#[test]
#[ignore = "a timing, run by hand: cargo test --release -p pieria-av1enc quant -- --ignored"]
fn time_the_levels() {
    let mut rng = Lcg(5);
    let rule = rules()[13];
    for reach in [0.5, 2.0, 20.0] {
        // Most coefficients of a block are far smaller than its largest.
        let mut one = || {
            let share = rng.next(1 << 30) as f64 / f64::from(1 << 29) - 1.0;
            share * share * share * reach * rule.step
        };
        let coefficients: Vec<f64> = (0..256).map(|_| one()).collect();
        for at in sets() {
            let mut out = vec![0; 256];
            let start = std::time::Instant::now();
            for _ in 0..20_000 {
                let from = std::hint::black_box(&coefficients);
                levels(at, from, &rule, std::hint::black_box(&mut out));
            }
            let each = start.elapsed().as_nanos() / 20_000;
            println!("{at:?} 256 coefficients up to {reach} steps: {each} ns");
        }
    }
}
