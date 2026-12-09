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
pub(crate) const PERIOD: usize = 128;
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

/// Cosines and sines of one angle per FFT point.
pub(crate) type Turns = [[f32; POINTS]; 2];

/// The cos and sin of `angle(j)` for each point j.
fn turns(angle: impl Fn(usize) -> f64) -> Turns {
    let (c, s): (Vec<f32>, Vec<f32>) = (0..POINTS).map(|j| turn(angle(j))).unzip();
    let array = |v: Vec<f32>| v.try_into().unwrap_or([0.0; POINTS]);
    [array(c), array(s)]
}

/// Each `(re, im)` rotated by its cos and sin in `turns`.
#[inline(always)]
fn rotate_all(
    re: &[f32; POINTS],
    im: &[f32; POINTS],
    [c, s]: &Turns,
) -> ([f32; POINTS], [f32; POINTS]) {
    let (mut out_re, mut out_im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
    let out = out_re.iter_mut().zip(&mut out_im);
    let given = re.iter().zip(im).zip(c.iter().zip(s));
    for ((r, i), ((&a, &b), (&c, &s))) in out.zip(given) {
        (*r, *i) = rotate(a, b, (c, s));
    }
    (out_re, out_im)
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
    /// e^(i pi s / 64), s < 32, cosines then sines, in the FFT's input order: s for input t
    /// is t with its five bits reversed.
    pre: Turns,
    /// What the FFT's output j is turned by: e^(i pi (2j + 1/2) phase / 32) below 16, then
    /// e^(i (2 pi phase - pi (2j + 1/2) phase / 32)), to be applied to its conjugate.
    post: Turns,
    /// Which sum each FFT input takes: its index with its five bits reversed.
    order: [u8; POINTS],
    /// The FFT of 32 points.
    fft: Fft,
    /// The turns laid out for `crate::simd`'s AVX2 copy of [`Analysis::modulate`].
    kernel: Kernel,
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
        let order = bit_reversed();
        let pre = turns(|t| {
            let s = order.get(t).copied().unwrap_or_default();
            pi * f64::from(s) / 64.0
        });
        let post = turns(|j| {
            let even = pi * (2.0 * j as f64 + 0.5) * phase / 32.0;
            if j < POINTS / 2 {
                even
            } else {
                2.0 * pi * phase - even
            }
        });
        Self {
            backwards,
            kernel: Kernel::new(&pre, &order, &post),
            pre,
            post,
            order,
            fft: Fft::new(POINTS),
            samples: vec![0.0; HISTORY + CORE],
        }
    }

    /// Splits one frame of 1024 core samples into its 32 slots of 32 subbands, and the next
    /// frame's first ones as far as `out` reaches, up to [`MAX_SLOTS`] in all.
    pub fn frame(&mut self, core: &[f32], out: &mut [[Complex; LOW]]) {
        self.frame_on::<false>(core, out);
    }

    /// [`Analysis::frame`] inlined into its caller; where `WIDE`, a caller compiled for AVX2
    /// (`crate::simd`), the loops it keeps out of line take AVX2 too.
    #[inline(always)]
    pub(crate) fn frame_on<const WIDE: bool>(&mut self, core: &[f32], out: &mut [[Complex; LOW]]) {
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
            let folded = fold::<WIDE>(&self.backwards, span);
            match WIDE.then(|| crate::simd::analysis(&folded, &self.kernel)) {
                Some(Some(wide)) => *slot = wide,
                _ => self.modulate(&folded, slot),
            }
        }
    }

    /// The slot [`Analysis::modulate`] gives from `folded`, and the one `crate::simd`'s AVX2
    /// copy gives where the processor has it: for `crate::twins`.
    pub(crate) fn modulations(
        &self,
        folded: &[f32; 64],
    ) -> (Option<[Complex; LOW]>, [Complex; LOW]) {
        let mut twin = [Complex::default(); LOW];
        self.modulate(folded, &mut twin);
        (crate::simd::analysis(folded, &self.kernel), twin)
    }

    /// One slot's subbands from its 64 folded sums.
    #[inline(always)]
    fn modulate(&self, folded: &[f32; 64], slot: &mut [Complex; LOW]) {
        // The sums each FFT input takes, s and s + 32, then turned; the turns are apart from
        // the reordering so that they run on all inputs at once.
        let (mut a, mut b) = ([0.0f32; POINTS], [0.0f32; POINTS]);
        for ((a, b), &s) in a.iter_mut().zip(&mut b).zip(&self.order) {
            let s = usize::from(s);
            *a = folded.get(s).copied().unwrap_or_default();
            *b = folded.get(s + POINTS).copied().unwrap_or_default();
        }
        let (mut re, mut im) = rotate_all(&a, &b, &self.pre);
        self.fft.run(&mut re, &mut im);
        // The second half's outputs are turned conjugated.
        for i in im.iter_mut().skip(POINTS / 2) {
            *i = -*i;
        }
        let (re, im) = rotate_all(&re, &im, &self.post);
        // Even subbands upwards from the first half, odd ones downwards from the second.
        let first = re.iter().zip(&im);
        let second = re.iter().zip(&im).rev();
        for (pair, ((r0, i0), (r1, i1))) in slot
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(first.zip(second))
        {
            *pair = [Complex { re: *r0, im: *i0 }, Complex { re: *r1, im: *i1 }];
        }
    }
}

/// The window `backwards` times the `TAPS` samples of `span`, tap n added into sum n mod 64:
/// with AVX2 where `WIDE` and the processor has it (`crate::simd`), the same bits either way.
#[inline(never)] // Inlined into the slot loop, the compiler stops vectorizing it.
fn fold<const WIDE: bool>(backwards: &[f32], span: &[f32]) -> [f32; 64] {
    if WIDE {
        crate::simd::fold(backwards, span)
    } else {
        fold_inlined(backwards, span)
    }
}

/// [`fold`] inlined into its caller: `crate::simd`'s twin.
#[inline(always)]
pub(crate) fn fold_inlined(backwards: &[f32], span: &[f32]) -> [f32; 64] {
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
    /// e^(i pi j / 64), j < 32, cosines then sines, in the FFT's input order: j for input t
    /// is t with its five bits reversed.
    pre: Turns,
    /// e^(i pi (4k + 1) / 256), k < 32.
    post: Turns,
    /// Which pair of subbands each FFT input takes: its index with its five bits reversed.
    order: [u8; POINTS],
    /// The FFT of 32 points.
    fft: Fft,
    /// The turns laid out for `crate::simd`'s AVX2 copy of [`modulate`].
    kernel: Kernel,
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
        let order = bit_reversed();
        let pre = turns(|t| {
            let j = order.get(t).copied().unwrap_or_default();
            pi * f64::from(j) / 64.0
        });
        let post = turns(|k| pi * (4.0 * k as f64 + 1.0) / 256.0);
        Self {
            window,
            kernel: Kernel::new(&pre, &order, &post),
            pre,
            post,
            order,
            fft: Fft::new(POINTS),
            past: vec![[0.0; PERIOD]; DEPTH],
            newest: 0,
        }
    }

    /// Joins one frame's 32 slots of 64 subbands into 2048 output samples.
    pub fn frame(&mut self, slots: &[[Complex; SUBBANDS]; SLOTS], out: &mut [f32]) {
        self.frame_on::<false>(slots, out);
    }

    /// [`Synthesis::frame`] inlined into its caller; where `WIDE`, a caller compiled for AVX2
    /// (`crate::simd`), the loops it keeps out of line take AVX2 too.
    #[inline(always)]
    pub(crate) fn frame_on<const WIDE: bool>(
        &mut self,
        slots: &[[Complex; SUBBANDS]; SLOTS],
        out: &mut [f32],
    ) {
        for (slot, samples) in slots.iter().zip(out.chunks_mut(SUBBANDS)) {
            self.newest = (self.newest + DEPTH - 1) % DEPTH;
            if let Some(newest) = self.past.get_mut(self.newest)
                && !(WIDE && crate::simd::synthesis(slot, &self.kernel, newest))
            {
                let turns = (&self.pre, &self.post);
                modulate(&self.fft, turns, &self.order, slot, newest);
            }
            for (y, v) in samples.iter_mut().zip(&self.windowed::<WIDE>()) {
                *y = *v;
            }
        }
    }

    /// The sums [`modulate`] gives from `slot`, and the ones `crate::simd`'s AVX2 copy gives
    /// where the processor has it: for `crate::twins`.
    pub(crate) fn modulations(
        &self,
        slot: &[Complex; SUBBANDS],
    ) -> (Option<[f32; PERIOD]>, [f32; PERIOD]) {
        let mut twin = [0.0; PERIOD];
        modulate(
            &self.fft,
            (&self.pre, &self.post),
            &self.order,
            slot,
            &mut twin,
        );
        let mut wide = [0.0; PERIOD];
        let ran = crate::simd::synthesis(slot, &self.kernel, &mut wide);
        (ran.then_some(wide), twin)
    }

    /// One slot's samples: each of the last `DEPTH` slots' sums, from the newest, times its
    /// part of the window, sample by sample in that order: with AVX2 where `WIDE` and the
    /// processor has it (`crate::simd`), the same bits either way.
    #[inline(never)] // Inlined into the slot loop, the compiler stops vectorizing it.
    fn windowed<const WIDE: bool>(&self) -> [f32; SUBBANDS] {
        if WIDE {
            crate::simd::windowed(self)
        } else {
            self.windowed_inlined()
        }
    }

    /// [`Synthesis::windowed`] inlined into its caller: `crate::simd`'s twin.
    #[inline(always)]
    pub(crate) fn windowed_inlined(&self) -> [f32; SUBBANDS] {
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
#[inline(always)]
fn modulate(
    fft: &Fft,
    (pre, post): (&Turns, &Turns),
    order: &[u8; POINTS],
    slot: &[Complex; SUBBANDS],
    v: &mut [f32; PERIOD],
) {
    // The DCT-IV inputs: a(2j) - i a(63 - 2j) for the real parts a, b(63 - 2j) - i b(2j) for
    // the imaginary parts b, reversed. Their sum goes to p, their difference to q. Each FFT
    // input t takes pair j, t with its bits reversed; the sums and turns, apart from that
    // reordering, run on all inputs at once.
    let [mut low_re, mut low_im, mut high_re, mut high_im] = [[0.0f32; POINTS]; 4];
    let lows = low_re.iter_mut().zip(&mut low_im);
    let highs = high_re.iter_mut().zip(&mut high_im);
    for (((lr, li), (hr, hi)), &j) in lows.zip(highs).zip(order) {
        let j = usize::from(j);
        let (low, high) = (slot.get(2 * j), slot.get(SUBBANDS - 1 - 2 * j));
        (*lr, *li) = low.map_or((0.0, 0.0), |x| (x.re, x.im));
        (*hr, *hi) = high.map_or((0.0, 0.0), |x| (x.re, x.im));
    }
    let [mut sum_re, mut sum_im, mut difference_re, mut difference_im] = [[0.0f32; POINTS]; 4];
    let sums = sum_re.iter_mut().zip(&mut sum_im);
    let differences = difference_re.iter_mut().zip(&mut difference_im);
    let lows = low_re.iter().zip(&low_im);
    let highs = high_re.iter().zip(&high_im);
    for (((sr, si), (dr, di)), ((lr, li), (hr, hi))) in sums.zip(differences).zip(lows.zip(highs)) {
        (*sr, *si) = (lr + hi, -(hr + li));
        (*dr, *di) = (lr - hi, li - hr);
    }
    let (mut p_re, mut p_im) = rotate_all(&sum_re, &sum_im, pre);
    let (mut q_re, mut q_im) = rotate_all(&difference_re, &difference_im, pre);
    fft.run(&mut p_re, &mut p_im);
    fft.run(&mut q_re, &mut q_im);
    let (p_re, p_im) = rotate_all(&p_re, &p_im, post);
    let (q_re, q_im) = rotate_all(&q_re, &q_im, post);
    let (low, high) = v.split_at_mut(SUBBANDS);
    let (low, high) = (low.as_chunks_mut::<2>().0, high.as_chunks_mut::<2>().0);
    // v(2k) and v(64 + 2k) from q's output k, v(63 - 2k) and v(127 - 2k) from p's.
    let q = q_re.iter().zip(&q_im);
    let p = p_re.iter().zip(&p_im).rev();
    for (([l0, l1], [h0, h1]), ((qr, qi), (pr, pi))) in low.iter_mut().zip(high).zip(q.zip(p)) {
        (*l0, *h0) = (*qr, -qi);
        (*l1, *h1) = (*pi, -pr);
    }
}

mod wide;

pub(crate) use wide::Kernel;
#[cfg(target_arch = "x86_64")]
pub(crate) use wide::Lanes8;

#[cfg(test)]
mod before;
#[cfg(test)]
mod direct;
#[cfg(test)]
mod tests;
