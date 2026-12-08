//! Inverse filtering, as `docs/observations/aac-sbr-invf.md` measured it: before the core's
//! subbands are copied up, each is whitened by a two-tap prediction worked out over the frame,
//! as strongly as the chirp factor of the noise band the copy lands in says. Each noise band's
//! inverse filtering mode, with the mode before it, sets where its chirp factor heads, and the
//! factor moves there from the last frame's.

use std::ops::Range;

use super::qmf::{Complex, LOW, MAX_SLOTS, SLOTS, SUBBANDS};
use super::syntax::MAX_NOISE_BANDS;
use super::{Bands, Patches};
use crate::tables::{SBR_CHIRP_FALLING, SBR_CHIRP_FLOOR, SBR_CHIRP_RISING, SBR_CHIRP_TARGETS};

/// The slots before a frame's first that its prediction reads.
pub const HISTORY: usize = 2;

/// Each noise band's chirp factor, the mode read last and the one before it, carried from
/// frame to frame. A band a header leaves out keeps all three until a header brings it back.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Chirps {
    factors: [f32; MAX_NOISE_BANDS],
    modes: [u8; MAX_NOISE_BANDS],
    last: [u8; MAX_NOISE_BANDS],
    count: usize,
}

impl Chirps {
    /// Takes a frame's modes, one per noise band: the ones read before become the last.
    /// ffmpeg takes them from every frame whose data reaches them, refused or not.
    pub fn read(&mut self, modes: &[u8]) {
        for ((now, last), &mode) in self.modes.iter_mut().zip(&mut self.last).zip(modes) {
            *last = *now;
            *now = mode;
        }
        self.count = modes.len().min(MAX_NOISE_BANDS);
    }

    /// Moves each band's factor toward the target its mode and last mode set: by
    /// [`SBR_CHIRP_FALLING`] of the way when the target is below the factor, by
    /// [`SBR_CHIRP_RISING`] otherwise. A factor below [`SBR_CHIRP_FLOOR`] becomes 0. Runs
    /// once for each frame with SBR, over the bands the last modes read.
    pub fn update(&mut self) {
        for ((factor, &mode), &last) in self
            .factors
            .iter_mut()
            .zip(&self.modes)
            .zip(&self.last)
            .take(self.count)
        {
            let target = SBR_CHIRP_TARGETS
                .get(usize::from(mode))
                .and_then(|row| row.get(usize::from(last)))
                .copied()
                .unwrap_or(0.0);
            let weight = if target < *factor {
                SBR_CHIRP_FALLING
            } else {
                SBR_CHIRP_RISING
            };
            let next = weight * target + (1.0 - weight) * *factor;
            *factor = if next < SBR_CHIRP_FLOOR { 0.0 } else { next };
        }
    }

    /// Noise band `band`'s chirp factor.
    pub fn factor(&self, band: usize) -> f32 {
        self.factors.get(band).copied().unwrap_or(0.0)
    }
}

/// Keeps a frame's last [`HISTORY`] slots of the core's subbands for the next frame's
/// prediction: those below `first`, where the frame's range started; nothing above, as ffmpeg
/// keeps them.
#[inline(always)]
pub fn keep(history: &mut [[Complex; LOW]; HISTORY], low: &[[Complex; LOW]], first: usize) {
    for (to, from) in history.iter_mut().zip(low.iter().skip(SLOTS - HISTORY)) {
        for (k, (x, y)) in to.iter_mut().zip(from).enumerate() {
            *x = if k < first { *y } else { Complex::default() };
        }
    }
}

/// Fills `slots` of `high` with the copies: each subband of the range takes its source
/// subband, whitened as the chirp factor of the noise band it lands in says. `history` and
/// `low` hold the source subbands' slots. Subbands of the range no copy reaches start empty.
/// With AVX2 for the loops it keeps out of line where `WIDE` (`crate::simd`).
#[inline(always)]
pub fn copies<const WIDE: bool>(
    high: &mut [[Complex; SUBBANDS]],
    slots: Range<usize>,
    (history, low): (&[[Complex; LOW]; HISTORY], &[[Complex; LOW]]),
    (bands, patches): (&Bands, &Patches),
    chirps: &Chirps,
) {
    let (kx, k2) = (usize::from(bands.first()), usize::from(bands.end()));
    let rows = high
        .get_mut(slots.start.min(slots.end)..slots.end.min(high.len()))
        .unwrap_or_default();
    // Only the range's subbands start empty: below it, the buffer keeps what it held.
    for row in rows.iter_mut() {
        for x in row.iter_mut().skip(kx) {
            *x = Complex::default();
        }
    }
    let source = Source { history, low };
    // The targets in runs that copy consecutive sources at one chirp factor; a source's
    // prediction only where a target whitens it, once however many targets copy it.
    let mut runs = [Run::default(); SUBBANDS];
    let mut count = 0usize;
    let mut whitened = [false; LOW];
    for t in kx..k2 {
        let Some(s) = patches
            .source(t as u8)
            .map(usize::from)
            .filter(|&s| s < LOW)
        else {
            continue;
        };
        let band = bands
            .noise()
            .iter()
            .take_while(|&&e| usize::from(e) <= t)
            .count();
        let factor = chirps.factor(band.saturating_sub(1));
        if let Some(w) = whitened.get_mut(s) {
            *w |= factor != 0.0;
        }
        let last = count.checked_sub(1).and_then(|r| runs.get_mut(r));
        match last {
            Some(r) if r.end == t && r.source + (r.end - r.start) == s && r.factor == factor => {
                r.end += 1;
            }
            _ => {
                if let Some(r) = runs.get_mut(count) {
                    *r = Run {
                        start: t,
                        end: t + 1,
                        source: s,
                        factor,
                    };
                    count += 1;
                }
            }
        }
    }
    let predictions = predictions::<WIDE>(source, &whitened);
    // Each target's coefficients times its chirp factor, real and imaginary parts apart:
    // x(l) + factor a0 x(l - 1) + factor² a1 x(l - 2).
    let mut taps = [[0.0f32; SUBBANDS]; 4];
    for run in runs.iter().take(count).filter(|r| r.factor != 0.0) {
        let from = predictions.get(run.source..).unwrap_or_default();
        for (t, (a0, a1)) in (run.start..run.end).zip(from) {
            let (c0, c1) = (scale(*a0, run.factor), scale(*a1, run.factor * run.factor));
            for (tap, v) in taps.iter_mut().zip([c0.re, c0.im, c1.re, c1.im]) {
                if let Some(x) = tap.get_mut(t) {
                    *x = v;
                }
            }
        }
    }
    for (row, l) in rows.iter_mut().zip(slots.start..) {
        let (now, one, two) = (source.row(l + HISTORY), source.row(l + 1), source.row(l));
        for run in runs.iter().take(count) {
            let (len, s) = (run.end - run.start, run.source);
            let out = row.get_mut(run.start..run.end).unwrap_or_default();
            let [x0, x1, x2] = [now, one, two].map(|r| r.get(s..s + len).unwrap_or_default());
            if run.factor == 0.0 {
                for (o, x) in out.iter_mut().zip(x0) {
                    *o = *x;
                }
            } else {
                let tap = |k: usize| {
                    let tap = taps.get(k).and_then(|t| t.get(run.start..run.end));
                    tap.unwrap_or_default()
                };
                whiten::<WIDE>(out, (x0, x1, x2), [tap(0), tap(1), tap(2), tap(3)]);
            }
        }
    }
}

/// Targets `start` to `end` (not included), copying sources from `source` on, whitened at
/// chirp factor `factor`.
#[derive(Debug, Clone, Copy, Default)]
struct Run {
    start: usize,
    end: usize,
    source: usize,
    factor: f32,
}

/// Whitens one slot of a run: x(l) + c0 x(l - 1) + c1 x(l - 2), from x(l), x(l - 1) and
/// x(l - 2), each target's c0 and c1 given as real and imaginary parts: with AVX2 where `WIDE`
/// and the processor has it (`crate::simd`), the same bits either way.
#[inline(never)] // Inlined into the slot loop, the compiler stops vectorizing it.
fn whiten<const WIDE: bool>(
    out: &mut [Complex],
    x: (&[Complex], &[Complex], &[Complex]),
    c: [&[f32]; 4],
) {
    if WIDE {
        crate::simd::whiten(out, x, c);
    } else {
        whiten_inlined(out, x, c);
    }
}

/// [`whiten`] inlined into its caller: `crate::simd`'s twin.
#[inline(always)]
pub(crate) fn whiten_inlined(
    out: &mut [Complex],
    (x0, x1, x2): (&[Complex], &[Complex], &[Complex]),
    [c0r, c0i, c1r, c1i]: [&[f32]; 4],
) {
    let x = x0.iter().zip(x1).zip(x2);
    let taps = c0r.iter().zip(c0i).zip(c1r).zip(c1i);
    for ((o, ((x0, x1), x2)), (((c0r, c0i), c1r), c1i)) in out.iter_mut().zip(x).zip(taps) {
        // As adding the products of complex values in turn.
        o.re = (x0.re + (c0r * x1.re - c0i * x1.im)) + (c1r * x2.re - c1i * x2.im);
        o.im = (x0.im + (c0r * x1.im + c0i * x1.re)) + (c1r * x2.im + c1i * x2.re);
    }
}

/// The source subbands' slots: [`HISTORY`] before the frame's first, then the frame's.
#[derive(Debug, Clone, Copy)]
struct Source<'a> {
    history: &'a [[Complex; LOW]; HISTORY],
    low: &'a [[Complex; LOW]],
}

/// A slot of nothing, for slots past the frame's.
const EMPTY: [Complex; LOW] = [Complex { re: 0.0, im: 0.0 }; LOW];

/// Slots a prediction reads: [`HISTORY`] before the frame's first, then up to [`MAX_SLOTS`].
pub(crate) const COLUMN: usize = HISTORY + MAX_SLOTS;

impl Source<'_> {
    /// Slot `i`, counting the history's first as 0; nothing past the frame's last.
    fn row(&self, i: usize) -> &[Complex; LOW] {
        match i.checked_sub(HISTORY) {
            None => self.history.get(i),
            Some(j) => self.low.get(j),
        }
        .unwrap_or(&EMPTY)
    }
}

/// Source subbands whose predictions are worked out side by side.
pub(crate) const LANES: usize = 4;

/// One value for each of [`LANES`] source subbands.
pub(crate) type Lanes = [f64; LANES];

/// The prediction ([`predictor`]) of each source subband `used` marks, made [`LANES`] subbands
/// at a time, each with the arithmetic it has alone; nothing for the rest. With AVX2 for the
/// sums where `WIDE` (`crate::simd`).
#[inline(always)]
fn predictions<const WIDE: bool>(
    source: Source<'_>,
    used: &[bool; LOW],
) -> [(Complex, Complex); LOW] {
    let mut out = [(Complex::default(), Complex::default()); LOW];
    let chunks = out.as_chunks_mut::<LANES>().0.iter_mut();
    for (chunk, wanted) in chunks.zip(used.as_chunks::<LANES>().0).enumerate() {
        let (out, wanted) = wanted;
        if !wanted.contains(&true) {
            continue;
        }
        let first = chunk * LANES;
        // The chunk's slots in 64-bit floats, real and imaginary parts apart.
        let mut re = [[0.0; LANES]; COLUMN];
        let mut im = [[0.0; LANES]; COLUMN];
        for (n, (re, im)) in re.iter_mut().zip(&mut im).enumerate() {
            let row = source.row(n).get(first..).unwrap_or_default();
            for ((r, i), x) in re.iter_mut().zip(im.iter_mut()).zip(row) {
                (*r, *i) = (f64::from(x.re), f64::from(x.im));
            }
        }
        let sums = sums::<WIDE>(&re, &im);
        for (j, o) in out.iter_mut().enumerate() {
            let lane = |[r, i]: &[Lanes; 2]| Wide {
                re: r.get(j).copied().unwrap_or_default(),
                im: i.get(j).copied().unwrap_or_default(),
            };
            *o = solve(sums.each_ref().map(lane));
        }
    }
    out
}

/// The sums [`solve`] takes, p01, p02, p11, p12 and p22 for each lane: p11's and p22's real
/// parts alone, the only ones it reads. Each adds its slots' terms in order, as
/// [`predictor`] does: with AVX2 where `WIDE` and the processor has it (`crate::simd`), the
/// same bits either way.
#[inline(never)] // Inlined into the chunk loop, the compiler stops vectorizing it.
fn sums<const WIDE: bool>(re: &[Lanes; COLUMN], im: &[Lanes; COLUMN]) -> [[Lanes; 2]; 5] {
    if WIDE {
        crate::simd::sums(re, im)
    } else {
        sums_inlined(re, im)
    }
}

/// [`sums`] inlined into its caller: `crate::simd`'s twin.
#[inline(always)]
pub(crate) fn sums_inlined(re: &[Lanes; COLUMN], im: &[Lanes; COLUMN]) -> [[Lanes; 2]; 5] {
    let mut p = [[[0.0; LANES]; 2]; 5];
    let slots = re.iter().zip(im);
    let windows = slots.clone().skip(2).zip(slots.clone().skip(1)).zip(slots);
    for (((r0, i0), (r1, i1)), (r2, i2)) in windows {
        let [
            [p01r, p01i],
            [p02r, p02i],
            [p11r, _],
            [p12r, p12i],
            [p22r, _],
        ] = &mut p;
        // Each term a times b's conjugate: a.re b.re + a.im b.im, a.im b.re - a.re b.im.
        add_dot(p01r, (r0, r1), (i0, i1));
        add_cross(p01i, (i0, r1), (r0, i1));
        add_dot(p02r, (r0, r2), (i0, i2));
        add_cross(p02i, (i0, r2), (r0, i2));
        add_dot(p11r, (r1, r1), (i1, i1));
        add_dot(p12r, (r1, r2), (i1, i2));
        add_cross(p12i, (i1, r2), (r1, i2));
        add_dot(p22r, (r2, r2), (i2, i2));
    }
    p
}

/// Adds a b + c d to `p`, lane by lane.
fn add_dot(p: &mut Lanes, (a, b): (&Lanes, &Lanes), (c, d): (&Lanes, &Lanes)) {
    for ((((p, a), b), c), d) in p.iter_mut().zip(a).zip(b).zip(c).zip(d) {
        *p += a * b + c * d;
    }
}

/// Adds a b - c d to `p`, lane by lane.
fn add_cross(p: &mut Lanes, (a, b): (&Lanes, &Lanes), (c, d): (&Lanes, &Lanes)) {
    for ((((p, a), b), c), d) in p.iter_mut().zip(a).zip(b).zip(c).zip(d) {
        *p += a * b - c * d;
    }
}

/// A complex value in 64-bit floats, for the prediction.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Wide {
    re: f64,
    im: f64,
}

impl Wide {
    fn add(self, b: Self) -> Self {
        Self {
            re: self.re + b.re,
            im: self.im + b.im,
        }
    }

    fn mul(self, b: Self) -> Self {
        Self {
            re: self.re * b.re - self.im * b.im,
            im: self.re * b.im + self.im * b.re,
        }
    }

    /// self times b's conjugate.
    fn mul_conj(self, b: Self) -> Self {
        Self {
            re: self.re * b.re + self.im * b.im,
            im: self.im * b.re - self.re * b.im,
        }
    }

    fn scale(self, s: f64) -> Self {
        Self {
            re: self.re * s,
            im: self.im * s,
        }
    }

    /// Whether the size is below [`LARGEST`], as `hypot` says: the squared size answers
    /// away from the edge, where its rounding can't change the answer, and `hypot` near it
    /// and for what isn't a number.
    fn below_largest(self) -> bool {
        let squared = self.re * self.re + self.im * self.im;
        if squared < 0.999 * LARGEST * LARGEST {
            true
        } else if squared > 1.001 * LARGEST * LARGEST {
            false
        } else {
            self.re.hypot(self.im) < LARGEST
        }
    }

    fn narrow(self) -> Complex {
        Complex {
            re: self.re as f32,
            im: self.im as f32,
        }
    }
}

/// A prediction whose either coefficient reaches this size is dropped: ffmpeg copies such a
/// subband unwhitened (`aac-sbr-invf.md`, "Large coefficients").
const LARGEST: f64 = 4.0;

/// The two coefficients (a0, a1) that predict each slot of a subband from the two before it
/// with the least squared error, x(n) + a0 x(n - 1) + a1 x(n - 2) summed over every slot that
/// has two before it, from its sums p01, p02, p11, p12 and p22 (pij the sum of x(n - i) times
/// the conjugate of x(n - j)). Worked out in 64-bit floats, as ffmpeg's output for very quiet
/// subbands needs. Zero where the slots leave them undetermined, as in a silent subband, or
/// where either reaches [`LARGEST`].
fn solve([p01, p02, p11, p12, p22]: [Wide; 5]) -> (Complex, Complex) {
    let det = p11.re * p22.re - (p12.re * p12.re + p12.im * p12.im);
    let none = (Complex::default(), Complex::default());
    if det == 0.0 || p11.re == 0.0 {
        return none;
    }
    // a1 = (p01 p12 - p02 p11) / det, a0 = -(p01 + a1 conj(p12)) / p11.
    let a1 = p01.mul(p12).add(p02.scale(-p11.re)).scale(1.0 / det);
    let a0 = p01.add(a1.mul_conj(p12)).scale(-1.0 / p11.re);
    if !(a0.below_largest() && a1.below_largest()) {
        // Too large, or not a number.
        return none;
    }
    (a0.narrow(), a1.narrow())
}

fn scale(a: Complex, s: f32) -> Complex {
    Complex {
        re: a.re * s,
        im: a.im * s,
    }
}

#[cfg(test)]
mod tests;
