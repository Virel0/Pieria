//! A call's slots, up to [`SLOTS`] at a time: each slot's inputs, band powers and transient
//! gains; the all-pass channels' chains in lanes (`super::lanes`); then each slot's outputs,
//! the delayed channels' read from the slots before. Every value is the one
//! `Channel::step` and `Transient::gain` give slot by slot, in the same order of
//! arithmetic; the tests keep those two and compare.

use super::{Decorrelator, HISTORY, MAX_BANDS, Source, Transient, flush, input};
use crate::ps::hybrid::MAX_HYBRID;
use crate::sbr::qmf::{Complex, SLOTS, SUBBANDS};
use crate::tables::PS_TRANSIENT;

/// The transient gains' state, a list per value, for the compiler to run the bands side by
/// side.
struct Levels {
    peak: [f32; MAX_BANDS],
    excess: [f32; MAX_BANDS],
    smooth: [f32; MAX_BANDS],
}

impl Levels {
    #[inline(always)]
    fn load(transients: &[Transient; MAX_BANDS]) -> Self {
        Self {
            peak: transients.map(|t| t.peak),
            excess: transients.map(|t| t.excess),
            smooth: transients.map(|t| t.smooth),
        }
    }

    #[inline(always)]
    fn store(&self, transients: &mut [Transient; MAX_BANDS]) {
        let levels = self.peak.iter().zip(&self.excess).zip(&self.smooth);
        for (t, ((&peak, &excess), &smooth)) in transients.iter_mut().zip(levels) {
            *t = Transient {
                peak,
                excess,
                smooth,
            };
        }
    }

    /// `Transient::gain` in every band: takes one slot's powers and gives its gains.
    #[inline(always)]
    fn gains(&mut self, power: &[f32; MAX_BANDS], gains: &mut [f32; MAX_BANDS]) {
        let (decay, smoothing, ratio) = PS_TRANSIENT;
        let (decay, smoothing, ratio) = (decay as f32, smoothing as f32, ratio as f32);
        let levels = self
            .peak
            .iter_mut()
            .zip(&mut self.excess)
            .zip(&mut self.smooth);
        for (((peak, excess), smooth), (&power, g)) in levels.zip(power.iter().zip(gains)) {
            *peak = flush((decay * *peak).max(power));
            *excess = flush(*excess + smoothing * (*peak - power - *excess));
            *smooth = flush(*smooth + smoothing * (power - *smooth));
            let limit = ratio * *excess;
            *g = if limit > *smooth {
                *smooth / limit
            } else {
                1.0
            };
        }
    }
}

/// x's power.
fn power(x: Complex) -> f32 {
    x.re * x.re + x.im * x.im
}

impl Decorrelator {
    /// [`Decorrelator::slots`] for up to [`SLOTS`] slots; `last` where they are the call's
    /// last.
    #[inline(always)]
    pub(super) fn piece(
        &mut self,
        hybrid: &[[Complex; MAX_HYBRID]],
        subbands: &[[Complex; SUBBANDS]],
        out_hybrid: &mut [[Complex; MAX_HYBRID]],
        out_subbands: &mut [[Complex; SUBBANDS]],
        last: bool,
    ) {
        let count = hybrid.len().min(subbands.len()).min(SLOTS);
        let count = count.min(out_hybrid.len()).min(out_subbands.len());
        let start = self.slot;
        self.inputs(hybrid, subbands, count);
        let all_pass = self.all_pass.min(self.channels.len());
        let (chains, delayed) = self.channels.split_at_mut(all_pass);
        let lanes = &mut *self.lanes;
        lanes.run(chains, start, count, last);
        let hybrid_channels = chains.get(..self.hybrid).unwrap_or_default();
        let first = self.split.subbands();
        let work = lanes.slots.iter().zip(lanes.gains.iter());
        let outputs = out_hybrid.iter_mut().zip(out_subbands.iter_mut());
        for (t, ((oh, os), (row, gains))) in outputs.zip(work).take(count).enumerate() {
            *oh = [Complex::default(); MAX_HYBRID];
            // Every subband from the split's first is written below.
            for o in os.iter_mut().take(first) {
                *o = Complex::default();
            }
            let lanes = row.re.iter().zip(&row.im);
            for (c, (&re, &im)) in hybrid_channels.iter().zip(lanes.clone()) {
                let g = gains.get(c.band).copied().unwrap_or(1.0);
                if let Source::Hybrid(j, _) = c.source
                    && let Some(o) = oh.get_mut(j)
                {
                    *o = Complex {
                        re: g * re,
                        im: g * im,
                    };
                }
            }
            // The whole subbands unscaled first: the all-pass ones' outputs, then the delayed
            // ones' inputs from the slots before.
            let chained = lanes
                .skip(self.hybrid)
                .take(chains.len() - hybrid_channels.len());
            for (o, (&re, &im)) in os.iter_mut().skip(first).zip(chained) {
                *o = Complex { re, im };
            }
            let mut channels = &*delayed;
            for &(d, from, to) in &self.delays {
                let (run, rest) = channels.split_at(channels.len().min(to - from));
                channels = rest;
                let to = os.get_mut(from..to).unwrap_or_default();
                if let Some(back) = t.checked_sub(d) {
                    let from = subbands.get(back).and_then(|s| s.get(from..));
                    for (o, x) in to.iter_mut().zip(from.unwrap_or_default()) {
                        *o = *x;
                    }
                } else {
                    let at = start.wrapping_add(t).wrapping_sub(d) % HISTORY;
                    for (o, c) in to.iter_mut().zip(run) {
                        *o = c.history.get(at).copied().unwrap_or_default();
                    }
                }
            }
            for &(band, from, to) in &self.runs {
                let g = gains.get(band).copied().unwrap_or(1.0);
                for o in os.get_mut(from..to).unwrap_or_default() {
                    *o = Complex {
                        re: g * o.re,
                        im: g * o.im,
                    };
                }
            }
        }
        // The delayed channels' history: their last inputs, where `Channel::step` keeps them.
        for c in delayed.iter_mut() {
            let Source::Subband(k) = c.source else {
                continue;
            };
            for t in count.saturating_sub(HISTORY)..count {
                let x = subbands.get(t).and_then(|s| s.get(k));
                let at = start.wrapping_add(t) % HISTORY;
                if let (Some(h), Some(x)) = (c.history.get_mut(at), x) {
                    *h = *x;
                }
            }
        }
        self.slot = start.wrapping_add(count);
    }

    /// The first `count` slots' inputs to the all-pass channels' lanes, and their transient
    /// gains.
    #[inline(always)]
    fn inputs(
        &mut self,
        hybrid: &[[Complex; MAX_HYBRID]],
        subbands: &[[Complex; SUBBANDS]],
        count: usize,
    ) {
        let first = self.split.subbands();
        let chains = self.channels.get(..self.all_pass).unwrap_or_default();
        let hybrid_channels = chains.get(..self.hybrid).unwrap_or_default();
        let whole = chains.len() - hybrid_channels.len();
        let mut levels = Levels::load(&self.transients);
        let lanes = &mut *self.lanes;
        let work = lanes.slots.iter_mut().zip(lanes.gains.iter_mut());
        for ((h, s), (row, gains)) in hybrid.iter().zip(subbands).zip(work).take(count) {
            // Each band's power adds its channels' in their order: the hybrid bands', then the
            // whole subbands' from the lowest.
            let mut powers = [0.0f32; MAX_BANDS];
            let lanes = row.re.iter_mut().zip(row.im.iter_mut());
            let mut lanes = lanes.take(chains.len());
            for (c, (re, im)) in hybrid_channels.iter().zip(lanes.by_ref()) {
                let x = input(c.source, h, s);
                (*re, *im) = (x.re, x.im);
                if let Some(p) = powers.get_mut(c.band) {
                    *p += power(x);
                }
            }
            for ((re, im), x) in lanes.zip(s.iter().skip(first).take(whole)) {
                (*re, *im) = (x.re, x.im);
            }
            for &(band, from, to) in &self.runs {
                if let Some(p) = powers.get_mut(band) {
                    let run = s.get(from..to).unwrap_or_default();
                    *p = run.iter().fold(*p, |p, &x| p + power(x));
                }
            }
            levels.gains(&powers, gains);
        }
        levels.store(&mut self.transients);
    }
}
