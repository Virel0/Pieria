//! SBR's QMF filter banks, as `docs/observations/aac-sbr-qmf.md` measured them: an analysis
//! bank splitting the core's output into 32 complex subbands, one slot of each per 32 core
//! samples, and a synthesis bank joining 64 subbands into the output at twice the core's rate.
//! Both are complex modulated banks over one measured window.

use crate::tables::{
    SBR_QMF_ANALYSIS_LAG, SBR_QMF_ANALYSIS_OFFSET, SBR_QMF_ANALYSIS_PHASE, SBR_QMF_ANALYSIS_SIGN,
    SBR_QMF_SYNTHESIS_PHASE, SBR_QMF_WINDOW,
};

/// Slots in a frame: 1024 core samples, 32 a slot.
pub const SLOTS: usize = 32;
/// The most slots the analysis gives from one frame's samples: its 32 and the next frame's
/// first 6, which the frame's last samples already reach.
pub const MAX_SLOTS: usize = 38;
/// The analysis bank's subbands.
pub const LOW: usize = 32;
/// The synthesis bank's subbands.
pub const SUBBANDS: usize = 64;
/// Core samples in a frame.
const CORE: usize = SLOTS * LOW;
/// The analysis window's taps.
const TAPS: usize = 320;
/// Core samples kept from frames before: as far back as the first slot reads.
const HISTORY: usize = 512;
/// Slots of subband samples a synthesis output slot draws on.
const DEPTH: usize = 10;
/// The synthesis modulation repeats, negated, every 128 taps.
const PERIOD: usize = 128;

/// A complex subband sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Complex {
    /// The real part.
    pub re: f32,
    /// The imaginary part.
    pub im: f32,
}

/// The synthesis window s(m), m from 0 to 640, from its measured first half.
fn synthesis_window(m: usize) -> f64 {
    let folded = if m <= 320 {
        m
    } else {
        640usize.saturating_sub(m)
    };
    SBR_QMF_WINDOW.get(folded).copied().unwrap_or_default()
}

/// Splits the core's output into 32 subbands, one slot per 32 samples.
#[derive(Debug, Clone)]
pub struct Analysis {
    /// a(n) with the sign of every other 64 taps folded in, n from 0 to 319.
    window: Vec<f32>,
    /// cos and sin of pi (k + 1/2) (r + phase) / 32, by k then r < 64.
    turn: Vec<(f32, f32)>,
    /// The last `HISTORY` core samples, then the frame's.
    samples: Vec<f32>,
}

impl Default for Analysis {
    fn default() -> Self {
        Self::new()
    }
}

impl Analysis {
    /// An analysis bank that has seen only silence.
    pub fn new() -> Self {
        let window = (0..TAPS)
            .map(|n| {
                let fold = if (n / 64).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                let a = f64::from(SBR_QMF_ANALYSIS_SIGN)
                    * synthesis_window(2 * n + SBR_QMF_ANALYSIS_OFFSET);
                (fold * a) as f32
            })
            .collect();
        let turn = (0..LOW)
            .flat_map(|k| {
                (0..64).map(move |r| {
                    let angle = std::f64::consts::PI
                        * (k as f64 + 0.5)
                        * (r as f64 + SBR_QMF_ANALYSIS_PHASE)
                        / 32.0;
                    (angle.cos() as f32, angle.sin() as f32)
                })
            })
            .collect();
        Self {
            window,
            turn,
            samples: vec![0.0; HISTORY + CORE],
        }
    }

    /// Splits one frame of 1024 core samples into its 32 slots of 32 subbands, and the next
    /// frame's first ones as far as `out` reaches, up to [`MAX_SLOTS`] in all.
    pub fn frame(&mut self, core: &[f32], out: &mut [[Complex; LOW]]) {
        self.samples.copy_within(CORE.., 0);
        for (to, from) in self
            .samples
            .iter_mut()
            .skip(HISTORY)
            .zip(core.iter().chain(std::iter::repeat(&0.0)))
        {
            *to = *from;
        }
        for (i, slot) in out.iter_mut().enumerate().take(MAX_SLOTS) {
            // Tap n reads sample HISTORY + 32 i - lag - n: the window runs backwards from it.
            let newest = HISTORY + 32 * i - SBR_QMF_ANALYSIS_LAG;
            let span = self
                .samples
                .get(newest + 1 - TAPS..=newest)
                .unwrap_or_default();
            let mut folded = [0.0f32; 64];
            for (n, (w, x)) in self.window.iter().zip(span.iter().rev()).enumerate() {
                if let Some(f) = folded.get_mut(n % 64) {
                    *f += w * x;
                }
            }
            for (k, sample) in slot.iter_mut().enumerate() {
                let turns = self.turn.get(64 * k..64 * k + 64).unwrap_or_default();
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for (u, (c, s)) in folded.iter().zip(turns) {
                    re += u * c;
                    im += u * s;
                }
                *sample = Complex { re, im };
            }
        }
    }
}

/// Joins 64 subbands into the output, 64 samples a slot.
#[derive(Debug, Clone)]
pub struct Synthesis {
    /// s(64 d + j), by d then j.
    window: Vec<f32>,
    /// cos and sin of pi (k + 1/2) (m + phase) / 64, by k then m < 128.
    turn: Vec<(f32, f32)>,
    /// Each of the last `DEPTH` slots' modulated sums, m < 128, newest first.
    past: Vec<[f32; PERIOD]>,
}

impl Default for Synthesis {
    fn default() -> Self {
        Self::new()
    }
}

impl Synthesis {
    /// A synthesis bank that has seen only silence.
    pub fn new() -> Self {
        let window = (0..DEPTH * SUBBANDS)
            .map(|m| synthesis_window(m) as f32)
            .collect();
        let turn = (0..SUBBANDS)
            .flat_map(|k| {
                (0..PERIOD).map(move |m| {
                    let angle = std::f64::consts::PI
                        * (k as f64 + 0.5)
                        * (m as f64 + SBR_QMF_SYNTHESIS_PHASE)
                        / 64.0;
                    (angle.cos() as f32, angle.sin() as f32)
                })
            })
            .collect();
        Self {
            window,
            turn,
            past: vec![[0.0; PERIOD]; DEPTH],
        }
    }

    /// Joins one frame's 32 slots of 64 subbands into 2048 output samples.
    pub fn frame(&mut self, slots: &[[Complex; SUBBANDS]; SLOTS], out: &mut [f32]) {
        for (slot, samples) in slots.iter().zip(out.chunks_mut(SUBBANDS)) {
            self.past.rotate_right(1);
            if let Some(newest) = self.past.first_mut() {
                for (m, v) in newest.iter_mut().enumerate() {
                    let mut sum = 0.0f32;
                    for (k, x) in slot.iter().enumerate() {
                        if let Some((c, s)) = self.turn.get(PERIOD * k + m) {
                            sum += x.re * c - x.im * s;
                        }
                    }
                    *v = sum;
                }
            }
            for (j, y) in samples.iter_mut().enumerate() {
                let mut sum = 0.0f32;
                for (d, sums) in self.past.iter().enumerate() {
                    let m = SUBBANDS * d + j;
                    let sign = if (m / PERIOD).is_multiple_of(2) {
                        1.0
                    } else {
                        -1.0
                    };
                    let w = self.window.get(m).copied().unwrap_or_default();
                    let v = sums.get(m % PERIOD).copied().unwrap_or_default();
                    sum += sign * w * v;
                }
                *y = sum;
            }
        }
    }
}

#[cfg(test)]
mod tests;
