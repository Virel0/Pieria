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

/// One subband's slots for a frame: [`HISTORY`] slots before its first, then its own and the
/// next frame's first, up to [`MAX_SLOTS`].
type Column = [Complex; HISTORY + MAX_SLOTS];

/// Keeps a frame's last [`HISTORY`] slots of the core's subbands for the next frame's
/// prediction: those below `first`, where the frame's range started; nothing above, as ffmpeg
/// keeps them.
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
pub fn copies(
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
    // Each source's column and prediction, made once however many targets copy it.
    let mut columns: [Option<(Column, (Complex, Complex))>; LOW] = [None; LOW];
    for t in kx..k2 {
        let Some(s) = patches.source(t as u8).map(usize::from) else {
            continue;
        };
        if let Some(c @ None) = columns.get_mut(s) {
            let x = column(history, low, s);
            *c = Some((x, predictor(&x)));
        }
        let Some(Some((column, (a0, a1)))) = columns.get(s) else {
            continue;
        };
        let band = bands
            .noise()
            .iter()
            .take_while(|&&e| usize::from(e) <= t)
            .count();
        let factor = chirps.factor(band.saturating_sub(1));
        for (row, l) in rows.iter_mut().zip(slots.start..) {
            if let Some(x) = row.get_mut(t) {
                *x = whiten(column, l, (*a0, *a1), factor);
            }
        }
    }
}

/// The column of subband `k` from the history slots and the frame's.
fn column(history: &[[Complex; LOW]; HISTORY], low: &[[Complex; LOW]], k: usize) -> Column {
    let mut out = [Complex::default(); HISTORY + MAX_SLOTS];
    for (to, from) in out.iter_mut().zip(history.iter().chain(low)) {
        *to = from.get(k).copied().unwrap_or_default();
    }
    out
}

/// A complex value in 64-bit floats, for the prediction.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Wide {
    re: f64,
    im: f64,
}

impl Wide {
    fn from(c: Complex) -> Self {
        Self {
            re: f64::from(c.re),
            im: f64::from(c.im),
        }
    }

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

    fn abs(self) -> f64 {
        self.re.hypot(self.im)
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

/// The two coefficients (a0, a1) that predict each slot of `x` from the two before it with
/// the least squared error, x(n) + a0 x(n - 1) + a1 x(n - 2) summed over every slot of `x`
/// that has two before it. Worked out in 64-bit floats, as ffmpeg's output for very quiet
/// subbands needs. Zero where the slots leave them undetermined, as in a silent subband, or
/// where either reaches [`LARGEST`].
pub fn predictor(x: &[Complex]) -> (Complex, Complex) {
    let zero = Wide::default();
    let (mut p01, mut p02, mut p11, mut p12, mut p22) = (zero, zero, zero, zero, zero);
    for w in x.windows(3) {
        let (Some(&x2), Some(&x1), Some(&x0)) = (w.first(), w.get(1), w.get(2)) else {
            continue;
        };
        let (x0, x1, x2) = (Wide::from(x0), Wide::from(x1), Wide::from(x2));
        p01 = p01.add(x0.mul_conj(x1));
        p02 = p02.add(x0.mul_conj(x2));
        p11 = p11.add(x1.mul_conj(x1));
        p12 = p12.add(x1.mul_conj(x2));
        p22 = p22.add(x2.mul_conj(x2));
    }
    let det = p11.re * p22.re - (p12.re * p12.re + p12.im * p12.im);
    let none = (Complex::default(), Complex::default());
    if det == 0.0 || p11.re == 0.0 {
        return none;
    }
    // a1 = (p01 p12 - p02 p11) / det, a0 = -(p01 + a1 conj(p12)) / p11.
    let a1 = p01.mul(p12).add(p02.scale(-p11.re)).scale(1.0 / det);
    let a0 = p01.add(a1.mul_conj(p12)).scale(-1.0 / p11.re);
    let (n0, n1) = (a0.abs(), a1.abs());
    if !(n0 < LARGEST && n1 < LARGEST) {
        // Too large, or not a number.
        return none;
    }
    (a0.narrow(), a1.narrow())
}

fn mul(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re * b.re - a.im * b.im,
        im: a.re * b.im + a.im * b.re,
    }
}

fn add(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re + b.re,
        im: a.im + b.im,
    }
}

fn scale(a: Complex, s: f32) -> Complex {
    Complex {
        re: a.re * s,
        im: a.im * s,
    }
}

/// Slot `l` of `x`'s frame whitened by `(a0, a1)` at chirp factor `factor`:
/// x(l) + factor a0 x(l - 1) + factor² a1 x(l - 2).
fn whiten(x: &Column, l: usize, (a0, a1): (Complex, Complex), factor: f32) -> Complex {
    let at = |i: usize| x.get(i).copied().unwrap_or_default();
    if factor == 0.0 {
        return at(l + HISTORY);
    }
    let one = mul(scale(a0, factor), at(l + 1));
    let two = mul(scale(a1, factor * factor), at(l));
    add(add(at(l + HISTORY), one), two)
}

#[cfg(test)]
mod tests;
