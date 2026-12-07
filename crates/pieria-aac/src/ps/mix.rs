//! Parametric stereo's two channels, as `docs/observations/aac-ps-mix.md` measured them: each
//! hybrid band and whole subband of each channel is a mix of the mono signal and the
//! decorrelated one, set per parameter band by its IID and ICC values and turned by its IPD
//! and OPD. The mixes move linearly from slot to slot, from the last envelope's to each
//! envelope's, which they reach at its last slot; at the stream's start they move from
//! silence.
//!
//! [`Stereo`] carries what ffmpeg carries from frame to frame: the low subbands' last slots for
//! the hybrid filters, the decorrelator, each envelope row's mixes, the last mixes, and the
//! phases' history. A change between the 20- and 34-band grids restarts the decorrelator and
//! the history and carries the last mixes over.

use crate::ps::decorrelate::Decorrelator;
use crate::ps::hybrid::{Hybrid, MAX_HYBRID, MAX_SPLIT, REACH, Split, hybrid_band, subband_band};
use crate::ps::{Frame, MAX_BANDS, MAX_ENVELOPES, Phases};
use crate::sbr::qmf::{Complex, SLOTS, SUBBANDS};
use crate::tables::{
    PS_MIX_COARSE, PS_MIX_CONJUGATE_20, PS_MIX_CONJUGATE_34, PS_MIX_FINE, PS_MIX_SMOOTHING,
};

mod maps;

use maps::{Values, carry, grid, phase_bands, values};

/// One channel's shares of the mono and decorrelated signals.
type Row = [Complex; 2];
/// A band's mix: the left channel's row, then the right's.
type Mix = [Row; 2];
/// Slots of subbands.
pub type Slots = [[Complex; SUBBANDS]; SLOTS];

const ZERO: Complex = Complex { re: 0.0, im: 0.0 };
const ONE: Complex = Complex { re: 1.0, im: 0.0 };
const ZERO_MIX: Mix = [[ZERO; 2]; 2];

/// Two channels from the mono SBR output, frame by frame.
#[derive(Debug, Clone)]
pub struct Stereo {
    split: Option<Split>,
    hybrid: Hybrid,
    decorrelator: Decorrelator,
    /// The split subbands' last slots before the next frame.
    lookback: [[Complex; MAX_SPLIT]; REACH],
    /// Each envelope row's last mixes; their imaginary parts stay where IPD and OPD don't
    /// write them.
    targets: [[Mix; MAX_BANDS]; MAX_ENVELOPES],
    /// The last envelope's mixes, where the next one starts.
    previous: [Mix; MAX_BANDS],
    /// Each band's last two IPD and OPD phasors.
    history: [[[Complex; 2]; 2]; MAX_BANDS],
    phases: bool,
}

impl Default for Stereo {
    fn default() -> Self {
        Self {
            split: None,
            hybrid: Hybrid::new(Split::Twenty),
            decorrelator: Decorrelator::new(Split::Twenty),
            lookback: [[ZERO; MAX_SPLIT]; REACH],
            targets: [[ZERO_MIX; MAX_BANDS]; MAX_ENVELOPES],
            previous: [ZERO_MIX; MAX_BANDS],
            history: [[[ONE; 2]; 2]; MAX_BANDS],
            phases: false,
        }
    }
}

impl Stereo {
    /// Silence before the first frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mixes one frame: `frame` its parametric stereo data as [`crate::ps::Reader`] read it;
    /// `mono` the mono SBR output's slots; `lookahead` the split subbands' next 6 slots, the
    /// next frame's first.
    pub fn frame(
        &mut self,
        frame: &Frame,
        mono: &Slots,
        lookahead: &[[Complex; MAX_SPLIT]; REACH],
        left: &mut Slots,
        right: &mut Slots,
    ) {
        let grid = grid(&frame.header);
        self.set_split(Split::for_bands(grid), grid);
        match frame.phases {
            Phases::Read => self.phases = true,
            Phases::Off => self.phases = false,
            Phases::Kept => {}
        }
        let (mut low, mut bands, mut decorrelated, mut subbands) = buffers();
        for (i, slot) in low.iter_mut().enumerate() {
            let source = if i < REACH {
                self.lookback.get(i).copied()
            } else if let Some(s) = mono.get(i - REACH) {
                s.first_chunk::<MAX_SPLIT>().copied()
            } else {
                lookahead.get(i - REACH - SLOTS).copied()
            };
            *slot = source.unwrap_or([ZERO; MAX_SPLIT]);
        }
        self.hybrid.analysis(&low, &mut bands);
        self.decorrelator
            .slots(&bands, mono, &mut decorrelated, &mut subbands);
        let signals = Signals {
            mono,
            bands: &bands,
            decorrelated: &decorrelated,
            subbands: &subbands,
        };
        for (e, (first, last)) in envelopes(frame).into_iter().enumerate() {
            let target = self.target(e, &values(frame, e, grid), frame, grid);
            for slot in first..=last {
                let t = (slot - first + 1) as f32 / (last - first + 1) as f32;
                self.mix_slot(slot, t, &target, grid, &signals, left, right);
            }
            self.previous = target;
        }
        for (keep, slot) in self
            .lookback
            .iter_mut()
            .zip(mono.iter().skip(SLOTS - REACH))
        {
            *keep = slot.first_chunk::<MAX_SPLIT>().copied().unwrap_or_default();
        }
    }

    /// Passes the mono signal to both channels and leaves every state as it was, as ffmpeg
    /// does for a frame whose parametric stereo data it refuses, and for frames before any
    /// header.
    pub fn bypass(&mut self, mono: &Slots, left: &mut Slots, right: &mut Slots) {
        *left = *mono;
        *right = *mono;
    }

    /// Moves to `split` on `grid` if it isn't the one in use: the decorrelator and the phases'
    /// history start again, and the last mixes move to the new grid.
    fn set_split(&mut self, split: Split, grid: usize) {
        if self.split == Some(split) {
            return;
        }
        if self.split.is_some() {
            self.previous = carry(&self.previous, grid);
        }
        self.split = Some(split);
        self.hybrid = Hybrid::new(split);
        self.decorrelator = Decorrelator::new(split);
        self.history = [[[ONE; 2]; 2]; MAX_BANDS];
    }

    /// Envelope row `e`'s mixes for `values`: each band's IID and ICC mix, turned by its
    /// smoothed IPD and OPD while they are on; while off only the real parts are written.
    fn target(
        &mut self,
        e: usize,
        values: &Values,
        frame: &Frame,
        grid: usize,
    ) -> [Mix; MAX_BANDS] {
        let fine = frame.header.iid.is_some_and(|m| m >= 3);
        let family = usize::from(frame.header.icc.is_some_and(|m| m >= 3));
        let turned = if self.phases { phase_bands(grid) } else { 0 };
        let mut rows = self
            .targets
            .get(e)
            .copied()
            .unwrap_or([ZERO_MIX; MAX_BANDS]);
        let bands = rows
            .iter_mut()
            .zip(&mut self.history)
            .enumerate()
            .take(grid);
        for (b, (mix, history)) in bands {
            let at = |v: &[i32; MAX_BANDS]| v.get(b).copied().unwrap_or(0);
            let h = matrix(fine, family, at(&values.iid), at(&values.icc));
            if b < turned {
                let [l, r] = smooth(history, at(&values.ipd), at(&values.opd));
                let [lm, ld, rm, rd] = h;
                *mix = [[scale(l, lm), scale(l, ld)], [scale(r, rm), scale(r, rd)]];
            } else {
                for (c, &h) in mix.iter_mut().flatten().zip(&h) {
                    c.re = h;
                }
            }
        }
        if let Some(t) = self.targets.get_mut(e) {
            *t = rows;
        }
        rows
    }

    /// Mixes one slot, `t` of the way from the last mixes to `target`.
    #[allow(clippy::too_many_arguments)]
    fn mix_slot(
        &self,
        slot: usize,
        t: f32,
        target: &[Mix; MAX_BANDS],
        grid: usize,
        s: &Signals<'_>,
        left: &mut Slots,
        right: &mut Slots,
    ) {
        let real = !self.phases;
        let step = |from: &Mix, to: &Mix| -> Mix {
            let mut m = ZERO_MIX;
            for ((o, f), g) in m
                .iter_mut()
                .flatten()
                .zip(from.iter().flatten())
                .zip(to.iter().flatten())
            {
                o.re = f.re + (g.re - f.re) * t;
                o.im = if real { 0.0 } else { f.im + (g.im - f.im) * t };
            }
            m
        };
        let mut now = [ZERO_MIX; MAX_BANDS];
        let mut turned = [ZERO_MIX; MAX_BANDS];
        for (b, (n, c)) in now.iter_mut().zip(turned.iter_mut()).enumerate().take(grid) {
            let from = self.previous.get(b).copied().unwrap_or(ZERO_MIX);
            let to = target.get(b).copied().unwrap_or(ZERO_MIX);
            *n = step(&from, &to);
            *c = step(&from.map(|r| r.map(conj)), &to);
        }
        let conjugate: &[u8] = match self.split {
            Some(Split::ThirtyFour) => &PS_MIX_CONJUGATE_34,
            _ => &PS_MIX_CONJUGATE_20,
        };
        let (Some(l), Some(r)) = (left.get_mut(slot), right.get_mut(slot)) else {
            return;
        };
        let mut joined = [[ZERO; MAX_HYBRID]; 2];
        let hybrid = s.bands.get(slot).zip(s.decorrelated.get(slot));
        if let Some((h, d)) = hybrid {
            for (j, (m, dv)) in h
                .iter()
                .zip(d)
                .enumerate()
                .take(self.hybrid.split().hybrid_bands())
            {
                let b = hybrid_band(grid, j);
                let table = if conjugate.iter().any(|&c| usize::from(c) == j) {
                    &turned
                } else {
                    &now
                };
                let mix = table.get(b).copied().unwrap_or(ZERO_MIX);
                for (out, row) in joined.iter_mut().zip(&mix) {
                    if let Some(o) = out.get_mut(j) {
                        *o = apply(row, *m, *dv);
                    }
                }
            }
        }
        let split = self.hybrid.split().subbands();
        let [jl, jr] = joined.map(|h| self.hybrid.synthesis(&h));
        for (k, (lo, ro)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            if k < split {
                *lo = jl.get(k).copied().unwrap_or(ZERO);
                *ro = jr.get(k).copied().unwrap_or(ZERO);
                continue;
            }
            let m = s
                .mono
                .get(slot)
                .and_then(|z| z.get(k))
                .copied()
                .unwrap_or(ZERO);
            let d = s
                .subbands
                .get(slot)
                .and_then(|z| z.get(k))
                .copied()
                .unwrap_or(ZERO);
            let [ml, mr] = now.get(subband_band(grid, k)).copied().unwrap_or(ZERO_MIX);
            *lo = apply(&ml, m, d);
            *ro = apply(&mr, m, d);
        }
    }
}

/// The signals of one frame the mixing reads.
struct Signals<'a> {
    mono: &'a Slots,
    bands: &'a [[Complex; MAX_HYBRID]],
    decorrelated: &'a [[Complex; MAX_HYBRID]],
    subbands: &'a Slots,
}

/// The working buffers of one frame: the split subbands with 6 slots either side, the hybrid
/// bands, their decorrelated signal, and the decorrelated subbands.
#[allow(clippy::type_complexity)]
fn buffers() -> (
    Vec<[Complex; MAX_SPLIT]>,
    Vec<[Complex; MAX_HYBRID]>,
    Vec<[Complex; MAX_HYBRID]>,
    Slots,
) {
    (
        vec![[ZERO; MAX_SPLIT]; SLOTS + 2 * REACH],
        vec![[ZERO; MAX_HYBRID]; SLOTS],
        vec![[ZERO; MAX_HYBRID]; SLOTS],
        [[ZERO; SUBBANDS]; SLOTS],
    )
}

/// Each envelope's first and last slot, the appended envelope and the one a frame of none
/// holds included. An envelope whose border equals the last one's has no slots: its mix is
/// reached at once.
fn envelopes(frame: &Frame) -> Vec<(usize, usize)> {
    let n = frame.envelopes;
    if n == 0 {
        return vec![(0, SLOTS - 1)];
    }
    if !frame.coded_borders {
        return (0..n)
            .map(|e| (SLOTS * e / n, SLOTS * (e + 1) / n - 1))
            .collect();
    }
    let mut out = Vec::with_capacity(MAX_ENVELOPES);
    let mut first = 0;
    for &b in frame.borders.iter().take(n) {
        let b = usize::from(b);
        out.push((first, b));
        first = b + 1;
    }
    if frame.appended {
        out.push((first, SLOTS - 1));
    }
    out
}

/// The mix of an IID and ICC value: left's shares, then right's.
fn matrix(fine: bool, family: usize, iid: i32, icc: i32) -> [f32; 4] {
    let icc = usize::try_from(icc).unwrap_or(0);
    let row = if fine {
        usize::try_from(iid + 15)
            .ok()
            .and_then(|i| PS_MIX_FINE.get(family)?.get(i)?.get(icc))
    } else {
        usize::try_from(iid + 7)
            .ok()
            .and_then(|i| PS_MIX_COARSE.get(family)?.get(i)?.get(icc))
    };
    row.copied()
        .unwrap_or([1.0, 0.0, 1.0, 0.0])
        .map(|v| v as f32)
}

/// A band's left and right turns: IPD and OPD each smoothed with the last two envelopes', the
/// left turned by OPD, the right by OPD less IPD.
fn smooth(history: &mut [[Complex; 2]; 2], ipd: i32, opd: i32) -> [Complex; 2] {
    let [w0, w1, w2] = PS_MIX_SMOOTHING.map(|w| w as f32);
    let now = [phasor(ipd), phasor(opd)];
    let [h0, h1] = *history;
    let mut s = [ZERO; 2];
    for (i, o) in s.iter_mut().enumerate() {
        let at = |h: &[Complex; 2]| h.get(i).copied().unwrap_or(ONE);
        let (a, b, c) = (at(&now), at(&h0), at(&h1));
        let (re, im) = (
            w0 * a.re + w1 * b.re + w2 * c.re,
            w0 * a.im + w1 * b.im + w2 * c.im,
        );
        let norm = (re * re + im * im).sqrt();
        *o = Complex {
            re: re / norm,
            im: im / norm,
        };
    }
    *history = [now, h0];
    let [ipd, opd] = s;
    [opd, mul(opd, conj(ipd))]
}

/// e^(i pi v / 4).
fn phasor(v: i32) -> Complex {
    let (sin, cos) = (std::f64::consts::FRAC_PI_4 * f64::from(v)).sin_cos();
    Complex {
        re: cos as f32,
        im: sin as f32,
    }
}

fn conj(c: Complex) -> Complex {
    Complex {
        re: c.re,
        im: -c.im,
    }
}

fn mul(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re * b.re - a.im * b.im,
        im: a.re * b.im + a.im * b.re,
    }
}

fn scale(c: Complex, k: f32) -> Complex {
    Complex {
        re: c.re * k,
        im: c.im * k,
    }
}

/// A channel's slot: its shares of the mono and decorrelated signals.
fn apply(row: &Row, mono: Complex, decorrelated: Complex) -> Complex {
    let [m, d] = *row;
    let (a, b) = (mul(m, mono), mul(d, decorrelated));
    Complex {
        re: a.re + b.re,
        im: a.im + b.im,
    }
}

#[cfg(test)]
mod tests;
