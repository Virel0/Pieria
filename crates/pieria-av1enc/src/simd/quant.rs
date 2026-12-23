//! Levels for a block's coefficients, small ones not worth their bits left out, by one rule
//! for every coefficient but the first.
//!
//! The rule is arithmetic in `f64`, which decides every level. The vector code guesses four
//! levels at a time in `f32` and knows how far off its arithmetic can be: a coefficient that
//! lies too near an edge between two levels to tell, or whose level is over [`SURE`], goes
//! through the rule itself, so the levels are the twin's on any coefficients.

use super::Level;

/// How a coefficient becomes a level.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rule {
    /// The quantizer's step, over 1.
    pub(crate) step: f64,
    /// What is added to a coefficient's steps before they are rounded down, 0 to 0.5.
    pub(crate) round: f64,
    /// The largest level, at least 1.
    pub(crate) most: i32,
    /// How far a coefficient unit moves the samples.
    pub(crate) gain: f64,
    /// The squared error of the samples a level of ±1 must save to be kept, 0 or more.
    pub(crate) worth: f64,
}

impl Rule {
    /// The squared error a level of ±1 saves for a coefficient of magnitude `x`.
    #[inline]
    pub(crate) fn saved(&self, x: f64) -> f64 {
        (x * x - (x - self.step) * (x - self.step)) * self.gain * self.gain
    }

    /// The level of the coefficient `x`.
    #[inline]
    pub(super) fn level(&self, x: f64) -> i32 {
        let size = x.abs();
        // Never below zero, so the conversion's rounding toward zero is its floor.
        let magnitude = ((size / self.step + self.round) as i32).min(self.most);
        let dropped = (magnitude == 1) & (self.saved(size) < self.worth);
        let magnitude = if dropped { 0 } else { magnitude };
        if x < 0.0 { -magnitude } else { magnitude }
    }

    /// The coefficient magnitude from which a level of ±1 is worth its bits: where
    /// [`Rule::saved`] is `worth`, up to rounding.
    #[cfg(any(target_arch = "x86_64", test))]
    pub(super) fn kept_from(&self) -> f64 {
        (self.worth / (self.gain * self.gain) + self.step * self.step) / (2.0 * self.step)
    }
}

/// The level of each of `coefficients` by `rule`, into `levels`, as many as the shorter
/// holds, with the instructions of `at`, which the processor must have.
pub(crate) fn levels(at: Level, coefficients: &[f64], rule: &Rule, levels: &mut [i32]) {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => super::x86::levels_sse41(coefficients, rule, levels),
        _ => levels_twin(coefficients, rule, levels),
    }
}

/// [`levels`] in plain Rust: its twin.
pub(crate) fn levels_twin(coefficients: &[f64], rule: &Rule, levels: &mut [i32]) {
    for (&x, level) in coefficients.iter().zip(levels) {
        *level = rule.level(x);
    }
}

#[cfg(test)]
mod tests;
