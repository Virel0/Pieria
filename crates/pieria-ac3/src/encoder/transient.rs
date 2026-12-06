//! Transient detection (ETSI TS 102 366, 7.2.2): which blocks of a channel switch to the two
//! short transforms because their new samples hold a sudden rise, against pre-echo.
//!
//! The samples are high-pass filtered (two cascaded biquads making a 4th-order Butterworth
//! filter at 8 kHz, as the clause's "cascaded biquad … with a cut-off of 8 kHz" asks; it gives
//! no coefficients), and each block's 256 new samples are cut into a tree of one, two and four
//! segments. A block switches when its peak is above the silence threshold and any segment's
//! peak is more than `1/T[j]` times the one before it on the same level (the last segment of
//! the block before counting as the one before the first).
//!
//! The filter starts afresh for each frame, 64 samples before the samples the frame's first
//! block looks back on, so a frame's decisions depend on its own samples alone: frames can be
//! encoded in any order, on any thread, and come out the same.

use super::frame::{BLOCKS, LOOKBACK, SPAN};
use crate::imdct::BLOCK;

/// Samples the filter runs on before the first window, to settle: its response falls by
/// more than 100 dB within them.
const WARM_UP: usize = 64;

/// The silence threshold: a block whose filtered peak is below it never switches.
const SILENCE: f32 = 100.0 / 32768.0;

/// The thresholds `T[j]` of levels 1 to 3.
const THRESHOLD: [f32; 3] = [0.1, 0.075, 0.05];

/// One biquad's coefficients, normalised: `b0`, `b1`, `b2`, `a1`, `a2`.
type Biquad = [f32; 5];

/// The detector's filter, for one sample rate.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Detector {
    stages: [Biquad; 2],
}

impl Detector {
    /// The filter for `sample_rate`.
    pub(crate) fn new(sample_rate: u32) -> Self {
        // The two sections' Q for a 4th-order Butterworth response: 1/(2·cos(π/8)) and
        // 1/(2·cos(3π/8)).
        let q = [0.541_196_1, 1.306_563];
        Self {
            stages: q.map(|q| high_pass(8000.0, f64::from(sample_rate), q)),
        }
    }

    /// Which of a frame's blocks switch in each full-bandwidth channel, from `pcm`: each
    /// channel's [`SPAN`] samples one after another, from [`LOOKBACK`] before the first block's
    /// window to the end of the last block's, `channels` of them. The filter starts [`WARM_UP`]
    /// samples before the first window, its output there thrown away. The channels are
    /// filtered side by side, each a lane of the same arithmetic.
    pub(crate) fn run(&self, pcm: &[f32], channels: usize) -> [[bool; BLOCKS]; LANES] {
        let start = LOOKBACK - WARM_UP;
        let zeros = [0f32; SPAN];
        let lane = |c: usize| {
            let samples = if c < channels {
                pcm.get(c * SPAN..(c + 1) * SPAN)
            } else {
                None
            };
            samples.unwrap_or(&zeros).get(start..).unwrap_or_default()
        };
        let [l0, l1, l2, l3, l4] = std::array::from_fn(lane);
        let lanes = l0.iter().zip(l1).zip(l2).zip(l3).zip(l4);
        let mut filter = Lanes::new(&self.stages);
        // The peak of each quarter block in each lane, from the first window's first half on.
        let mut quarters = [[0f32; LANES]; 4 * (BLOCKS + 1)];
        for (i, ((((&a, &b), &c), &d), &e)) in lanes.enumerate() {
            let y = filter.run([a, b, c, d, e]);
            if let Some(peak) = i
                .checked_sub(WARM_UP)
                .and_then(|j| quarters.get_mut(j / (BLOCK / 4)))
            {
                for (p, v) in peak.iter_mut().zip(y) {
                    *p = p.max(v.abs());
                }
            }
        }
        std::array::from_fn(|c| {
            let lane: [f32; 4 * (BLOCKS + 1)] = std::array::from_fn(|i| {
                quarters
                    .get(i)
                    .and_then(|q| q.get(c))
                    .copied()
                    .unwrap_or(0.0)
            });
            decide(&lane)
        })
    }
}

/// How many channels the detector filters side by side: every full-bandwidth channel.
pub(crate) const LANES: usize = 5;

/// The filter's state for every lane.
struct Lanes {
    coefficients: [Biquad; 2],
    state: [[[f32; LANES]; 2]; 2],
}

impl Lanes {
    fn new(coefficients: &[Biquad; 2]) -> Self {
        Self {
            coefficients: *coefficients,
            state: [[[0.0; LANES]; 2]; 2],
        }
    }

    /// One sample of each lane through both biquads (direct form II).
    #[inline]
    fn run(&mut self, mut x: [f32; LANES]) -> [f32; LANES] {
        for ([b0, b1, b2, a1, a2], [w1, w2]) in self.coefficients.iter().zip(&mut self.state) {
            for ((v, s1), s2) in x.iter_mut().zip(w1.iter_mut()).zip(w2.iter_mut()) {
                let w0 = *v - a1 * *s1 - a2 * *s2;
                *v = b0 * w0 + b1 * *s1 + b2 * *s2;
                (*s2, *s1) = (*s1, w0);
            }
        }
        x
    }
}

/// Which blocks switch, from the peaks of a channel's quarter blocks: the first window's first
/// half, then each block's new samples.
fn decide(quarters: &[f32]) -> [bool; BLOCKS] {
    let mut blocks = quarters.as_chunks::<4>().0.iter().map(|q| Tree::new(q));
    let mut before = blocks.next().map_or([0.0; 3], |first| first.last());
    let mut switch = [false; BLOCKS];
    for (s, tree) in switch.iter_mut().zip(blocks) {
        *s = tree.peaks[0] >= SILENCE && tree.rises_from(&before);
        before = tree.last();
    }
    switch
}

/// The peaks of one block's segments: level 1's one, level 2's two, level 3's four.
struct Tree {
    peaks: [f32; 7],
}

impl Tree {
    /// The tree of a block whose quarters' peaks are `quarters`.
    fn new(quarters: &[f32]) -> Self {
        let q = |i: usize| quarters.get(i).copied().unwrap_or(0.0);
        let (q0, q1, q2, q3) = (q(0), q(1), q(2), q(3));
        let (h0, h1) = (q0.max(q1), q2.max(q3));
        Self {
            peaks: [h0.max(h1), h0, h1, q0, q1, q2, q3],
        }
    }

    /// The last segment's peak on each level.
    fn last(&self) -> [f32; 3] {
        [self.peaks[0], self.peaks[2], self.peaks[6]]
    }

    /// Whether any segment rises past its level's threshold over the one before it.
    fn rises_from(&self, before: &[f32; 3]) -> bool {
        let levels: [(&[f32], f32, f32); 3] = [
            (&self.peaks[..1], before[0], THRESHOLD[0]),
            (&self.peaks[1..3], before[1], THRESHOLD[1]),
            (&self.peaks[3..], before[2], THRESHOLD[2]),
        ];
        levels.iter().any(|&(peaks, first, t)| {
            let mut previous = first;
            peaks.iter().any(|&p| {
                let rise = p * t > previous;
                previous = p;
                rise
            })
        })
    }
}

/// A high-pass biquad at `cutoff` Hz with quality `q`, by the bilinear transform.
fn high_pass(cutoff: f64, rate: f64, q: f64) -> Biquad {
    let w = std::f64::consts::TAU * cutoff / rate;
    let (cos, alpha) = (w.cos(), w.sin() / (2.0 * q));
    let a0 = 1.0 + alpha;
    let b = (1.0 + cos) / 2.0 / a0;
    [
        b as f32,
        (-2.0 * b) as f32,
        b as f32,
        (-2.0 * cos / a0) as f32,
        ((1.0 - alpha) / a0) as f32,
    ]
}

#[cfg(test)]
mod tests;
