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
        let turn = (0..64)
            .flat_map(|r| {
                (0..LOW).map(move |k| {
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
            // Term by term across the subbands, each sum still adding the terms in order.
            *slot = [Complex::default(); LOW];
            for (u, turns) in folded.iter().zip(self.turn.as_chunks::<LOW>().0) {
                for (sample, (c, s)) in slot.iter_mut().zip(turns) {
                    sample.re += u * c;
                    sample.im += u * s;
                }
            }
        }
    }
}

/// Joins 64 subbands into the output, 64 samples a slot.
#[derive(Debug, Clone)]
pub struct Synthesis {
    /// s(64 d + j), by d then j, its sign flipped where (64 d + j) / 128 is odd.
    window: Vec<f32>,
    /// cos and sin of pi (k + 1/2) (m + phase) / 64, by k then m < 128.
    turn: Vec<(f32, f32)>,
    /// Each of the last `DEPTH` slots' modulated sums, m < 128, in a ring.
    past: Vec<[f32; PERIOD]>,
    /// Where in `past` the newest is.
    newest: usize,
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
            .map(|m| {
                let sign = if (m / PERIOD).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                sign * synthesis_window(m) as f32
            })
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
            newest: 0,
        }
    }

    /// Joins one frame's 32 slots of 64 subbands into 2048 output samples.
    pub fn frame(&mut self, slots: &[[Complex; SUBBANDS]; SLOTS], out: &mut [f32]) {
        for (slot, samples) in slots.iter().zip(out.chunks_mut(SUBBANDS)) {
            self.newest = (self.newest + DEPTH - 1) % DEPTH;
            if let Some(newest) = self.past.get_mut(self.newest) {
                // Subband by subband, each sum still adds the subbands in order.
                *newest = [0.0; PERIOD];
                for (x, turns) in slot.iter().zip(self.turn.as_chunks::<PERIOD>().0) {
                    for (v, (c, s)) in newest.iter_mut().zip(turns) {
                        *v += x.re * c - x.im * s;
                    }
                }
            }
            samples.fill(0.0);
            // Slot by slot from the newest, each sample still adding them in that order.
            for (d, window) in self.window.as_chunks::<SUBBANDS>().0.iter().enumerate() {
                let sums = self.past.get((self.newest + d) % DEPTH);
                let half = sums
                    .and_then(|v| v.get((SUBBANDS * d) % PERIOD..))
                    .unwrap_or_default();
                for ((y, w), v) in samples.iter_mut().zip(window).zip(half) {
                    *y += w * v;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
