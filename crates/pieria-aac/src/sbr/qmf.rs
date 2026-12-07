//! SBR's QMF filter banks, as `docs/observations/aac-sbr-qmf.md` measured them: an analysis
//! bank splitting the core's output into 32 complex subbands, one slot of each per 32 core
//! samples, and a synthesis bank joining 64 subbands into the output at twice the core's rate.
//! Both are complex modulated banks over one measured window. Each slot's modulation runs as
//! complex FFTs of 32 points between two rotations, one for the analysis and two for the
//! synthesis, in place of the plain sums `qmf/direct.rs` keeps for the tests to check them by.

use pieria_vorbis::Fft;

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
/// The points of the FFT each bank runs on.
const POINTS: usize = 32;

// The synthesis is a DCT-IV and a DST-IV of 64 points only with this phase.
const _: () = assert!(SBR_QMF_SYNTHESIS_PHASE == 0.5);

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

/// cos and sin of `angle`.
fn turn(angle: f64) -> (f32, f32) {
    (angle.cos() as f32, angle.sin() as f32)
}

/// Where each of the FFT's inputs goes: its index with its five bits reversed.
fn bit_reversed() -> [u8; POINTS] {
    std::array::from_fn(|i| (i as u8).reverse_bits() >> 3)
}

/// Rotates `(re, im)` by `(c, s)`, a cos and sin.
#[inline]
fn rotate(re: f32, im: f32, (c, s): (f32, f32)) -> (f32, f32) {
    (re * c - im * s, re * s + im * c)
}

/// Puts `(re, im)` in the FFT's input at `to`.
#[inline]
fn place(re: &mut [f32; POINTS], im: &mut [f32; POINTS], to: u8, value: (f32, f32)) {
    if let (Some(r), Some(i)) = (re.get_mut(usize::from(to)), im.get_mut(usize::from(to))) {
        (*r, *i) = value;
    }
}

/// Splits the core's output into 32 subbands, one slot per 32 samples.
///
/// Slot l's subband k is X(k), the sum over r < 64 of u(r) e^(i pi (k + 1/2) (r + phase) / 32),
/// u the 64 folded window sums. Term r + 32 turns i (-1)^k further than term r, so X(k) is
/// the sum over s < 32 of (u(s) ± i u(s + 32)) e^(i pi (k + 1/2) (s + phase) / 32), + for
/// even k. Call A(k) the same sum with + for every k, up to 63. With k + 1/2 = 2j + 1/2,
/// A(2j) is e^(i pi (2j + 1/2) phase / 32) times F(j), F the FFT (e^(+2 pi i js / 32)) of
/// g(s) = (u(s) + i u(s + 32)) e^(i pi s / 64). The even subbands are A(2j), j < 16; since
/// 63 - k + 1/2 = 64 - (k + 1/2), the odd ones k = 63 - 2j, j from 16, are e^(2 pi i phase)
/// times the conjugate of A(2j). One FFT of 32 points gives all 32 subbands.
#[derive(Debug, Clone)]
pub struct Analysis {
    /// a(n) with the sign of every other 64 taps folded in, n from 319 down to 0.
    backwards: Vec<f32>,
    /// e^(i pi s / 64), s < 32.
    pre: Vec<(f32, f32)>,
    /// What the FFT's output j is turned by: e^(i pi (2j + 1/2) phase / 32) below 16, then
    /// e^(i (2 pi phase - pi (2j + 1/2) phase / 32)), to be applied to its conjugate.
    post: Vec<(f32, f32)>,
    /// Where each FFT input goes.
    order: [u8; POINTS],
    /// The FFT of 32 points.
    fft: Fft,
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
        let backwards = (0..TAPS)
            .rev()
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
        let pi = std::f64::consts::PI;
        let phase = SBR_QMF_ANALYSIS_PHASE;
        let pre = (0..POINTS).map(|s| turn(pi * s as f64 / 64.0)).collect();
        let post = (0..POINTS)
            .map(|j| {
                let even = pi * (2.0 * j as f64 + 0.5) * phase / 32.0;
                if j < POINTS / 2 {
                    turn(even)
                } else {
                    turn(2.0 * pi * phase - even)
                }
            })
            .collect();
        Self {
            backwards,
            pre,
            post,
            order: bit_reversed(),
            fft: Fft::new(POINTS),
            samples: vec![0.0; HISTORY + CORE],
        }
    }

    /// Splits one frame of 1024 core samples into its 32 slots of 32 subbands, and the next
    /// frame's first ones as far as `out` reaches, up to [`MAX_SLOTS`] in all.
    pub fn frame(&mut self, core: &[f32], out: &mut [[Complex; LOW]]) {
        self.samples.copy_within(CORE.., 0);
        let kept = HISTORY.min(self.samples.len());
        let (_, frame) = self.samples.split_at_mut(kept);
        let given = core.len().min(frame.len());
        let (filled, rest) = frame.split_at_mut(given);
        filled.copy_from_slice(core.get(..given).unwrap_or_default());
        rest.fill(0.0);
        for (i, slot) in out.iter_mut().enumerate().take(MAX_SLOTS) {
            // Tap n reads sample HISTORY + 32 i - lag - n: the window runs backwards from it.
            let newest = HISTORY + 32 * i - SBR_QMF_ANALYSIS_LAG;
            let span = self
                .samples
                .get(newest + 1 - TAPS..=newest)
                .unwrap_or_default();
            let folded = fold(&self.backwards, span);
            self.modulate(&folded, slot);
        }
    }

    /// One slot's subbands from its 64 folded sums.
    fn modulate(&self, folded: &[f32; 64], slot: &mut [Complex; LOW]) {
        let (low, high) = folded.split_at(POINTS);
        let (mut re, mut im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
        for (((&a, &b), &turn), &to) in low.iter().zip(high).zip(&self.pre).zip(&self.order) {
            place(&mut re, &mut im, to, rotate(a, b, turn));
        }
        self.fft.run(&mut re, &mut im);
        let outputs = || re.iter().zip(&im).zip(&self.post);
        // Even subbands upwards from the first half, odd ones downwards from the second.
        for (sample, ((&r, &i), &turn)) in slot.iter_mut().step_by(2).zip(outputs()) {
            let (re, im) = rotate(r, i, turn);
            *sample = Complex { re, im };
        }
        let second = outputs().skip(POINTS / 2);
        for (sample, ((&r, &i), &turn)) in slot.iter_mut().rev().step_by(2).zip(second) {
            let (re, im) = rotate(r, -i, turn);
            *sample = Complex { re, im };
        }
    }
}

/// The window `backwards` times the `TAPS` samples of `span`, tap n added into sum n mod 64.
#[inline(never)] // Inlined into the slot loop, the compiler stops vectorizing it.
fn fold(backwards: &[f32], span: &[f32]) -> [f32; 64] {
    // Span sample 64 c + j meets tap 319 - 64 c - j, which adds to sum 63 - j: the sums come
    // out reversed. Taking the blocks of 64 from the last keeps each sum adding its taps in
    // order of n.
    let mut folded = [0.0f32; 64];
    let blocks = backwards.as_chunks::<64>().0.iter().rev();
    for (w, x) in blocks.zip(span.as_chunks::<64>().0.iter().rev()) {
        for ((f, w), x) in folded.iter_mut().zip(w).zip(x) {
            *f += w * x;
        }
    }
    folded.reverse();
    folded
}

/// Joins 64 subbands into the output, 64 samples a slot.
///
/// Slot l's modulated sums are v(m), m < 128, the real part of the sum over k < 64 of x(k)
/// e^(i pi (k + 1/2) (m + 1/2) / 64): for m < 64, the DCT-IV of the real parts less the
/// DST-IV of the imaginary ones, and v(127 - m) minus their sum. The DST-IV of b is the DCT-IV
/// of b reversed with every other output negated, and each DCT-IV of 64 points is an FFT of
/// 32 between two rotations, its even outputs the real parts and its odd ones, backwards, the
/// imaginary parts. The two FFTs run on the sum and the difference of the two DCT-IVs'
/// inputs, which are the halves of v each needs.
#[derive(Debug, Clone)]
pub struct Synthesis {
    /// s(64 d + j), by d then j, its sign flipped where (64 d + j) / 128 is odd.
    window: Vec<f32>,
    /// e^(i pi j / 64), j < 32.
    pre: Vec<(f32, f32)>,
    /// e^(i pi (4k + 1) / 256), k < 32.
    post: Vec<(f32, f32)>,
    /// Where each FFT input goes.
    order: [u8; POINTS],
    /// The FFT of 32 points.
    fft: Fft,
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
        let pi = std::f64::consts::PI;
        let pre = (0..POINTS).map(|j| turn(pi * j as f64 / 64.0)).collect();
        let post = (0..POINTS)
            .map(|k| turn(pi * (4.0 * k as f64 + 1.0) / 256.0))
            .collect();
        Self {
            window,
            pre,
            post,
            order: bit_reversed(),
            fft: Fft::new(POINTS),
            past: vec![[0.0; PERIOD]; DEPTH],
            newest: 0,
        }
    }

    /// Joins one frame's 32 slots of 64 subbands into 2048 output samples.
    pub fn frame(&mut self, slots: &[[Complex; SUBBANDS]; SLOTS], out: &mut [f32]) {
        for (slot, samples) in slots.iter().zip(out.chunks_mut(SUBBANDS)) {
            self.newest = (self.newest + DEPTH - 1) % DEPTH;
            if let Some(newest) = self.past.get_mut(self.newest) {
                modulate(&self.fft, &self.pre, &self.post, &self.order, slot, newest);
            }
            for (y, v) in samples.iter_mut().zip(&self.windowed()) {
                *y = *v;
            }
        }
    }

    /// One slot's samples: each of the last `DEPTH` slots' sums, from the newest, times its
    /// part of the window, sample by sample in that order.
    #[inline(never)] // Inlined into the slot loop, the compiler stops vectorizing it.
    fn windowed(&self) -> [f32; SUBBANDS] {
        let mut out = [0.0f32; SUBBANDS];
        for (d, window) in self.window.as_chunks::<SUBBANDS>().0.iter().enumerate() {
            // Slot d reads its sums from 64 d mod 128 on: the first half or the second.
            let Some(half) = self
                .past
                .get((self.newest + d) % DEPTH)
                .and_then(|v| v.as_chunks::<SUBBANDS>().0.get(d % 2))
            else {
                continue;
            };
            for ((y, w), v) in out.iter_mut().zip(window).zip(half) {
                *y += w * v;
            }
        }
        out
    }
}

/// One synthesis slot's modulated sums `v` from its 64 subbands.
fn modulate(
    fft: &Fft,
    pre: &[(f32, f32)],
    post: &[(f32, f32)],
    order: &[u8; POINTS],
    slot: &[Complex; SUBBANDS],
    v: &mut [f32; PERIOD],
) {
    // The DCT-IV inputs: a(2j) - i a(63 - 2j) for the real parts a, b(63 - 2j) - i b(2j) for
    // the imaginary parts b, reversed. Their sum goes to p, their difference to q.
    let (mut p_re, mut p_im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
    let (mut q_re, mut q_im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
    let pairs = slot.iter().step_by(2).zip(slot.iter().rev().step_by(2));
    for (((low, high), &turn), &to) in pairs.zip(pre).zip(order) {
        let sum = rotate(low.re + high.im, -(high.re + low.im), turn);
        let difference = rotate(low.re - high.im, low.im - high.re, turn);
        place(&mut p_re, &mut p_im, to, sum);
        place(&mut q_re, &mut q_im, to, difference);
    }
    fft.run(&mut p_re, &mut p_im);
    fft.run(&mut q_re, &mut q_im);
    let (low, high) = v.split_at_mut(SUBBANDS);
    let (low, high) = (low.as_chunks_mut::<2>().0, high.as_chunks_mut::<2>().0);
    let p = p_re.iter().zip(&p_im).zip(post);
    let q = q_re.iter().zip(&q_im).zip(post);
    // v(2k) and v(64 + 2k) from q's output k, v(63 - 2k) and v(127 - 2k) from p's.
    for (([l, _], [h, _]), ((&r, &i), &turn)) in low.iter_mut().zip(high.iter_mut()).zip(q) {
        let (re, im) = rotate(r, i, turn);
        (*l, *h) = (re, -im);
    }
    let backwards = low.iter_mut().rev().zip(high.iter_mut().rev());
    for (([_, l], [_, h]), ((&r, &i), &turn)) in backwards.zip(p) {
        let (re, im) = rotate(r, i, turn);
        (*l, *h) = (im, -re);
    }
}

#[cfg(test)]
mod direct;
#[cfg(test)]
mod tests;
