//! From decoded bands to samples (RFC 6716, 4.3.6 and 4.3.7): the bands' energies put back,
//! the inverse MDCT and its overlap, the post-filter, the de-emphasis, and what the next frame
//! needs of this one; and the concealment of a lost frame with shaped noise. The transform,
//! the post-filter and the de-emphasis take `FMA`: with it true, each product added to
//! something is fused with the addition (`crate::simd`).

use super::band::lcg;
use super::tables::EBANDS;
use super::{
    BANDS, CeltDecoder, HISTORY, Header, MAX_PERIOD, MIN_PERIOD, OVERLAP, SILENT, energy, pvq,
};
use crate::simd::madd;

/// The post-filter's three taps for each tap set (4.3.7.1).
pub(super) const GAINS: [[f32; 3]; 3] = [
    [10048.0 / 32768.0, 7112.0 / 32768.0, 4248.0 / 32768.0],
    [15200.0 / 32768.0, 8784.0 / 32768.0, 0.0],
    [26208.0 / 32768.0, 3280.0 / 32768.0, 0.0],
];
/// The de-emphasis filter's coefficient.
pub(super) const PREEMPHASIS: f32 = 0.850_006_1;

impl CeltDecoder {
    /// Turns the decoded bands in `self.x` into `n` samples per channel in `out`, and keeps what
    /// the next frame needs: with FMA where the processor has it, unless the decoder is
    /// [`CeltDecoder::plain`] (`crate::simd`).
    pub(super) fn synthesize(
        &mut self,
        n: usize,
        lm: usize,
        header: &Header,
        out: &mut [f32],
        stride: usize,
    ) {
        if self.fused() {
            crate::simd::synthesize(self, n, lm, header, out, stride);
        } else {
            self.synthesize_with::<false>(n, lm, header, out, stride);
        }
    }

    /// [`CeltDecoder::synthesize`], fused with `FMA`, inlined into its caller, so that a caller
    /// compiled for FMA compiles it for FMA too.
    #[inline(always)]
    pub(crate) fn synthesize_with<const FMA: bool>(
        &mut self,
        n: usize,
        lm: usize,
        header: &Header,
        out: &mut [f32],
        stride: usize,
    ) {
        let c = self.stream_channels;
        let mut amps = [[0f32; BANDS]; 2];
        energy::amplitudes(&self.energy, &mut amps, (self.start, self.end), c);
        if header.silence {
            amps = [[0.0; BANDS]; 2];
            self.energy = [[SILENT; BANDS]; 2];
        }
        self.denormalise(n, lm, &amps, c);
        let blocks = if header.transient { 1 << lm } else { 1 };
        self.inverse::<FMA>(n, lm, blocks);
        self.postfilter::<FMA>(n, lm, header.postfilter);
        let [e0, e1] = &mut self.energy;
        if c == 1 {
            *e1 = *e0;
        }
        if header.transient {
            for (l, e) in self.log_e.iter_mut().zip(self.energy.iter()) {
                l.iter_mut().zip(e.iter()).for_each(|(l, &e)| *l = l.min(e));
            }
        } else {
            self.log_e2 = self.log_e;
            self.log_e = self.energy;
            let step = (1 << lm) as f32 * 0.001;
            for (b, e) in self.background.iter_mut().zip(self.energy.iter()) {
                b.iter_mut()
                    .zip(e.iter())
                    .for_each(|(b, &e)| *b = (*b + step).min(e));
            }
        }
        let uncoded = |band: usize| band < self.start || band >= self.end;
        for ((e, l), l2) in self
            .energy
            .iter_mut()
            .zip(&mut self.log_e)
            .zip(&mut self.log_e2)
        {
            for (band, ((e, l), l2)) in e
                .iter_mut()
                .zip(l.iter_mut())
                .zip(l2.iter_mut())
                .enumerate()
            {
                if uncoded(band) {
                    (*e, *l, *l2) = (0.0, SILENT, SILENT);
                }
            }
        }
        self.deemphasis::<FMA>(n, out, stride);
    }

    /// Scales each band's unit shape by its amplitude into `self.freq`, for `c` channels, and
    /// gives a mono frame to both output channels or mixes a stereo one for a mono output.
    fn denormalise(&mut self, n: usize, lm: usize, amps: &[[f32; BANDS]; 2], c: usize) {
        self.freq.fill(0.0);
        for (ch, amps) in amps.iter().enumerate().take(c) {
            for (band, &g) in amps.iter().enumerate().take(self.end).skip(self.start) {
                let (lo, hi) = bins(band, lm);
                let (Some(f), Some(x)) = (
                    self.freq.get_mut(ch * n + lo..ch * n + hi),
                    self.x.get(ch * n + lo..ch * n + hi),
                ) else {
                    continue;
                };
                f.iter_mut().zip(x.iter()).for_each(|(f, &x)| *f = x * g);
            }
        }
        if self.channels == 2 && c == 1 {
            self.freq.copy_within(..n, n);
        } else if self.channels == 1 && c == 2 {
            for i in 0..n {
                let (a, b) = (
                    self.freq.get(i).copied().unwrap_or(0.0),
                    self.freq.get(n + i).copied().unwrap_or(0.0),
                );
                if let Some(f) = self.freq.get_mut(i) {
                    *f = 0.5 * (a + b);
                }
            }
        }
    }

    /// Shifts each channel's history by `n`, then runs the inverse MDCTs of `self.freq` into
    /// it, `blocks` interleaved short transforms or one long one, overlapping the frame before.
    #[inline(always)]
    fn inverse<const FMA: bool>(&mut self, n: usize, lm: usize, blocks: usize) {
        let (n2, shift) = if blocks > 1 { (120, 3) } else { (n, 3 - lm) };
        for ch in 0..self.channels {
            let Some(h) = self.history.get_mut(ch) else {
                continue;
            };
            h.copy_within(n..HISTORY, 0);
            // The frame starts n before the end of the history; the overlap kept from the
            // frame before, just past the end, moves to its start and is added to.
            let frame = HISTORY - n;
            h.copy_within(HISTORY..HISTORY + OVERLAP, frame);
            let x = h.get_mut(frame..).unwrap_or_default();
            let input = self.freq.get(ch * n..).unwrap_or_default();
            for b in 0..blocks {
                let at = n2 * b;
                let (Some(dst), Some(src)) = (x.get_mut(at..), input.get(b..)) else {
                    continue;
                };
                self.mdct.backward_with::<FMA>(src, dst, shift, blocks);
            }
        }
    }

    /// Applies the post-filter of the frame before and of this one, cross-fading between them
    /// over the overlap (4.3.7.1), then keeps this frame's.
    #[inline(always)]
    fn postfilter<const FMA: bool>(&mut self, n: usize, lm: usize, new: (usize, f32, usize)) {
        let [old, current] = self.postfilter;
        let window = self.mdct.window;
        let short = 120;
        for h in self.history.iter_mut().take(self.channels) {
            let at = HISTORY - n;
            let (t0, t1) = (old.0.max(MIN_PERIOD), current.0.max(MIN_PERIOD));
            comb_filter::<FMA>(
                h,
                at,
                (t0, t1),
                short,
                (old.1, current.1),
                (old.2, current.2),
                &window,
            );
            if lm != 0 {
                let t2 = new.0;
                comb_filter::<FMA>(
                    h,
                    at + short,
                    (t1, t2),
                    n - short,
                    (current.1, new.1),
                    (current.2, new.2),
                    &window,
                );
            }
        }
        let current = (current.0.max(MIN_PERIOD), current.1, current.2);
        self.postfilter = if lm != 0 { [new, new] } else { [current, new] };
    }

    /// Undoes the encoder's pre-emphasis and writes `n` samples per channel, full scale at 1.
    #[inline(always)]
    fn deemphasis<const FMA: bool>(&mut self, n: usize, out: &mut [f32], stride: usize) {
        let (first, second) = out.split_at_mut(stride.min(out.len()));
        let outs = [first, second];
        let channels = self.history.iter().zip(self.preemph.iter_mut()).zip(outs);
        for ((h, mem), out) in channels.take(self.channels) {
            let src = h.get(HISTORY - n..HISTORY).unwrap_or_default();
            *mem = deemphasize::<FMA>(src, out, *mem);
        }
    }

    /// Conceals a lost frame with noise shaped by the last energies, fading out over the first
    /// losses and holding the background level after five.
    pub(super) fn conceal(&mut self, n: usize, lm: usize, out: &mut [f32], stride: usize) {
        let c = self.channels;
        let mut amps = [[0f32; BANDS]; 2];
        if self.loss_count >= 5 {
            energy::amplitudes(&self.background, &mut amps, (self.start, self.end), c);
        } else {
            let decay = if self.loss_count == 0 { 1.5 } else { 0.5 };
            for e in self.energy.iter_mut().take(c) {
                e.iter_mut()
                    .take(self.end)
                    .skip(self.start)
                    .for_each(|e| *e -= decay);
            }
            energy::amplitudes(&self.energy, &mut amps, (self.start, self.end), c);
        }
        self.x.fill(0.0);
        let mut seed = self.rng;
        for ch in 0..c {
            for band in self.start..BANDS {
                let (lo, hi) = bins(band, lm);
                let Some(x) = self.x.get_mut(ch * n + lo..ch * n + hi) else {
                    continue;
                };
                for v in x.iter_mut() {
                    seed = lcg(seed);
                    *v = ((seed as i32) >> 20) as f32;
                }
                pvq::renormalise(x, 1.0);
            }
        }
        self.rng = seed;
        let stream = self.stream_channels;
        self.stream_channels = c;
        self.denormalise(n, lm, &amps, c);
        self.stream_channels = stream;
        self.inverse::<false>(n, lm, 1);
        self.deemphasis::<false>(n, out, stride);
        self.loss_count += 1;
    }
}

/// Runs the de-emphasis filter `y[n] = x[n] + a y[n - 1]` over `src` into `out`, scaled to full
/// scale at 1, from the filter's state `mem` (`a y[n - 1]`), and gives the state after. Four
/// samples at a time, each block's own sums first and the carry from the block before added
/// once, so the blocks' work overlaps instead of waiting on each sample.
#[inline(always)]
pub(crate) fn deemphasize<const FMA: bool>(src: &[f32], out: &mut [f32], mem: f32) -> f32 {
    const A: f32 = PREEMPHASIS;
    const A2: f32 = A * A;
    const A3: f32 = A2 * A;
    const A4: f32 = A3 * A;
    const SCALE: f32 = 1.0 / 32768.0;
    // y[n - 1], recovered from the state.
    let mut carry = mem / A;
    let done = src.len().min(out.len()) / 4 * 4;
    let blocks = src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0);
    for ([x0, x1, x2, x3], [y0, y1, y2, y3]) in blocks {
        let s1 = madd::<FMA>(A, *x0, *x1);
        let s2 = madd::<FMA>(A, s1, *x2);
        let s3 = madd::<FMA>(A, s2, *x3);
        *y0 = madd::<FMA>(A, carry, *x0) * SCALE;
        *y1 = madd::<FMA>(A2, carry, s1) * SCALE;
        *y2 = madd::<FMA>(A3, carry, s2) * SCALE;
        carry = madd::<FMA>(A4, carry, s3);
        *y3 = carry * SCALE;
    }
    let tail = src.get(done..).unwrap_or_default();
    for (y, &x) in out.get_mut(done..).unwrap_or_default().iter_mut().zip(tail) {
        carry = madd::<FMA>(A, carry, x);
        *y = carry * SCALE;
    }
    A * carry
}

/// The bins of band `band` at frame size `lm`.
fn bins(band: usize, lm: usize) -> (usize, usize) {
    let at = |i: usize| usize::try_from(EBANDS.get(i).copied().unwrap_or(0)).unwrap_or(0) << lm;
    (at(band), at(band + 1))
}

/// The post-filter: a comb filter at period `t.1` and gains `g.1`, cross-faded from `t.0` and
/// `g.0` over the overlap, run in place on `n` samples of `h` from `at` (`comb_filter`).
#[inline(always)]
pub(crate) fn comb_filter<const FMA: bool>(
    h: &mut [f32],
    at: usize,
    t: (usize, usize),
    n: usize,
    g: (f32, f32),
    tapset: (usize, usize),
    window: &[f32; OVERLAP],
) {
    let taps = |gain: f32, set: usize| {
        let row = GAINS.get(set).copied().unwrap_or([0.0; 3]);
        [gain * row[0], gain * row[1], gain * row[2]]
    };
    if g.0 == 0.0 && g.1 == 0.0 {
        return;
    }
    let old = taps(g.0, tapset.0);
    let new = taps(g.1, tapset.1);
    // A filter of gain 0 has no period to speak of (a frame without one codes 0): read where
    // the other reads, so every read stays behind the sample being filtered.
    let t = match g {
        (0.0, _) => (t.1, t.1),
        (_, 0.0) => (t.0, t.0),
        _ => t,
    };
    let fade = n.min(OVERLAP);
    comb_run(h, at, fade, t, |i, x0: &[f32], x1: &[f32]| {
        let w = window.get(i).copied().unwrap_or(1.0);
        let f = w * w;
        madd::<FMA>(
            f,
            comb_taps::<FMA>(new, x1),
            (1.0 - f) * comb_taps::<FMA>(old, x0),
        )
    });
    comb_run(h, at + fade, n - fade, (t.1, t.1), |_, _, x1: &[f32]| {
        comb_taps::<FMA>(new, x1)
    });
}

/// The three taps of a comb filter on the five samples around the period.
#[inline(always)]
fn comb_taps<const FMA: bool>(g: [f32; 3], x: &[f32]) -> f32 {
    match x {
        [a, b, c, d, e] => madd::<FMA>(g[2], a + e, madd::<FMA>(g[1], b + d, g[0] * c)),
        _ => 0.0,
    }
}

/// Adds `filter` of the five samples around each period back to each of `n` samples of `h`
/// from `at`, in place, in runs short enough that every sample read is already final.
#[inline(always)]
fn comb_run(
    h: &mut [f32],
    at: usize,
    n: usize,
    t: (usize, usize),
    filter: impl Fn(usize, &[f32], &[f32]) -> f32,
) {
    let run = t.0.min(t.1).saturating_sub(2).max(1);
    let mut i = 0;
    while i < n {
        let p = at + i;
        let len = run.min(n - i);
        let (past, now) = h.split_at_mut(p.min(h.len()));
        let window = |t: usize| {
            let from = p.saturating_sub(t + 2);
            past.get(from..from + len + 4).unwrap_or_default()
        };
        let (w0, w1) = (window(t.0), window(t.1));
        let now = now.get_mut(..len).unwrap_or_default();
        for (j, ((y, x0), x1)) in now
            .iter_mut()
            .zip(w0.windows(5))
            .zip(w1.windows(5))
            .enumerate()
        {
            *y += filter(i + j, x0, x1);
        }
        i += len;
    }
}

/// Keeps [`MAX_PERIOD`] in use: the history must reach back past the longest period.
const _: () = assert!(HISTORY >= MAX_PERIOD + 960);
