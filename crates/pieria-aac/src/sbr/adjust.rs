//! How SBR scales its copies of the core to the energies the envelopes ask for, as
//! `docs/observations/aac-sbr-adjust.md` measured it: one gain per subband and envelope, held
//! by a limiter over bands of the range, then smoothed over slots. Noise floors and sinusoids
//! are not added here yet.

use std::ops::Range;

use super::qmf::{Complex, SLOTS, SUBBANDS};
use super::{Bands, MAX_EDGES, Patches};
use crate::tables::{
    SBR_ENVELOPE_SHIFT, SBR_LIMITER_BOOST, SBR_LIMITER_OCTAVES, SBR_LIMITS, SBR_SMOOTHING,
};

/// The slots before the current one that smoothing draws on.
const HISTORY: usize = 4;

/// The header's fields that set how gains are made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdjustSettings {
    /// limiter_bands: 0 for one limiter band over the range, 1 to 3 for more.
    pub limiter_bands: u8,
    /// limiter_gains: 0 to 2 hold gains to -3, 0 or +3 dB over their limiter band's; 3 sets
    /// no limit.
    pub limiter_gains: u8,
    /// interpol_freq: each subband its own gain; without it, one gain a band.
    pub interpolation: bool,
    /// Smoothing on (the header's smoothing_mode bit clear): gains change gradually over
    /// slots.
    pub smoothing: bool,
}

/// The energy per subband and slot an envelope value asks for: in 1.5 dB steps, or in 3 dB
/// steps with `three_db`.
pub fn envelope_energy(value: u8, three_db: bool) -> f32 {
    let v = f32::from(value);
    let steps = if three_db { v } else { v / 2.0 };
    (steps - SBR_ENVELOPE_SHIFT as f32).exp2()
}

/// The limiter's bands: edges taken from the low-resolution bands and the copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limiter {
    edges: [u8; MAX_EDGES],
    len: usize,
}

impl Limiter {
    /// The limiter bands for `limiter_bands` 0 to 3. From the low-resolution edges and each
    /// copy's first subband, walking up, of two edges closer than the setting's octaves the
    /// upper goes unless it starts a copy or ends the last, else the lower unless it does.
    /// The range's end can go: ffmpeg then leaves the subbands above the last edge empty.
    pub fn new(bands: &Bands, patches: &Patches, limiter_bands: u8) -> Self {
        let low = bands.low();
        let mut out = Self {
            edges: [0; MAX_EDGES],
            len: 0,
        };
        let (Some(&first), Some(&end)) = (low.first(), low.last()) else {
            return out;
        };
        let Some(&octaves) = usize::from(limiter_bands)
            .checked_sub(1)
            .and_then(|i| SBR_LIMITER_OCTAVES.get(i))
        else {
            let [a, b, ..] = &mut out.edges;
            (*a, *b) = (first, end);
            out.len = 2;
            return out;
        };
        let mut present = [false; MAX_EDGES];
        let mut kept = [false; MAX_EDGES];
        let mark = |set: &mut [bool; MAX_EDGES], e: u8| {
            if let Some(v) = set.get_mut(usize::from(e)) {
                *v = true;
            }
        };
        for &e in low {
            mark(&mut present, e);
        }
        for p in patches.as_slice() {
            mark(&mut present, p.start);
            mark(&mut kept, p.start);
        }
        if let Some(p) = patches.as_slice().last() {
            mark(&mut kept, p.end);
        }
        for (e, _) in present.iter().enumerate().filter(|&(_, &p)| p) {
            if let Some(slot) = out.edges.get_mut(out.len) {
                *slot = e as u8;
                out.len += 1;
            }
        }
        let is_kept = |e: u8| kept.get(usize::from(e)).copied().unwrap_or(false);
        let mut k = 1;
        while k < out.len {
            let pair = out.edges.get(k - 1..=k).unwrap_or_default();
            let &[lo, hi] = pair else { break };
            if (f32::from(hi) / f32::from(lo)).log2() < octaves {
                if !is_kept(hi) {
                    out.remove(k);
                    continue;
                }
                if !is_kept(lo) {
                    // The walk goes on from the kept edge's next neighbour, as ffmpeg's does.
                    out.remove(k - 1);
                    continue;
                }
            }
            k += 1;
        }
        out
    }

    fn remove(&mut self, i: usize) {
        if i < self.len {
            self.edges.copy_within(i + 1..self.len, i);
            self.len -= 1;
        }
    }

    /// The edges, lowest first.
    pub fn edges(&self) -> &[u8] {
        self.edges.get(..self.len).unwrap_or_default()
    }
}

/// One envelope of a frame.
#[derive(Debug, Clone)]
pub struct Envelope<'a> {
    /// The slots it covers.
    pub slots: Range<usize>,
    /// Whether its bands are the high-resolution ones, else the low-resolution ones.
    pub high_resolution: bool,
    /// The energy each band asks for ([`envelope_energy`]), lowest band first.
    pub energies: &'a [f32],
}

/// Scales the copies in SBR's range, frame after frame.
#[derive(Debug, Clone)]
pub struct Adjuster {
    settings: AdjustSettings,
    bands: Bands,
    limiter: Limiter,
    /// The gains of the last `HISTORY` slots, the latest first.
    history: [[f32; SUBBANDS]; HISTORY],
}

impl Adjuster {
    /// An adjuster for the range `bands` and `patches` fill, before any frame.
    pub fn new(bands: &Bands, patches: &Patches, settings: AdjustSettings) -> Self {
        Self {
            settings,
            bands: *bands,
            limiter: Limiter::new(bands, patches, settings.limiter_bands),
            history: [[0.0; SUBBANDS]; HISTORY],
        }
    }

    /// The limiter bands in use.
    pub fn limiter(&self) -> &Limiter {
        &self.limiter
    }

    /// Scales SBR's range of one frame's subbands, which hold the copies, by each envelope's
    /// gains.
    pub fn frame(&mut self, slots: &mut [[Complex; SUBBANDS]; SLOTS], envelopes: &[Envelope<'_>]) {
        let range = usize::from(self.bands.first())..usize::from(self.bands.end());
        for envelope in envelopes {
            let gains = self.gains(slots, envelope);
            let span = envelope.slots.start.min(SLOTS)..envelope.slots.end.min(SLOTS);
            for slot in slots.get_mut(span).unwrap_or_default() {
                for t in range.clone() {
                    let g = gains.get(t).copied().unwrap_or_default();
                    let mut applied = g;
                    if self.settings.smoothing {
                        let (now, past) = SBR_SMOOTHING.split_at(1);
                        applied = now.first().copied().unwrap_or(1.0) * g;
                        for (w, h) in past.iter().zip(&self.history) {
                            applied += w * h.get(t).copied().unwrap_or_default();
                        }
                    }
                    if let Some(x) = slot.get_mut(t) {
                        x.re *= applied;
                        x.im *= applied;
                    }
                }
                self.history.rotate_right(1);
                if let Some(latest) = self.history.first_mut() {
                    *latest = gains;
                }
            }
        }
    }

    /// One envelope's gain for each subband of the range, before smoothing.
    fn gains(
        &self,
        slots: &[[Complex; SUBBANDS]; SLOTS],
        envelope: &Envelope<'_>,
    ) -> [f32; SUBBANDS] {
        let edges = if envelope.high_resolution {
            self.bands.high()
        } else {
            self.bands.low()
        };
        let span = slots
            .get(envelope.slots.start.min(SLOTS)..envelope.slots.end.min(SLOTS))
            .unwrap_or_default();
        let n = span.len().max(1) as f32;
        let mut energy = [0.0f32; SUBBANDS];
        let mut wanted = [0.0f32; SUBBANDS];
        for (b, pair) in edges.windows(2).enumerate() {
            let &[lo, hi] = pair else { continue };
            let band = usize::from(lo)..usize::from(hi);
            let asked = envelope.energies.get(b).copied().unwrap_or_default();
            for t in band.clone() {
                let e = span
                    .iter()
                    .map(|s| s.get(t).map_or(0.0, |x| x.re * x.re + x.im * x.im))
                    .sum::<f32>();
                if let (Some(to), Some(w)) = (energy.get_mut(t), wanted.get_mut(t)) {
                    *to = e / n;
                    *w = asked;
                }
            }
            if !self.settings.interpolation {
                // One energy for the band: the mean over all its subbands, copied or not.
                let all = energy.get(band.clone()).unwrap_or_default();
                let mean = all.iter().sum::<f32>() / all.len().max(1) as f32;
                for e in energy.get_mut(band).unwrap_or_default() {
                    *e = mean;
                }
            }
        }
        let limit = SBR_LIMITS
            .get(usize::from(self.settings.limiter_gains))
            .copied();
        let mut out = [0.0f32; SUBBANDS];
        for pair in self.limiter.edges().windows(2) {
            let &[lo, hi] = pair else { continue };
            let band = usize::from(lo)..usize::from(hi);
            let e = energy.get(band.clone()).unwrap_or_default();
            let w = wanted.get(band.clone()).unwrap_or_default();
            let (sum_e, sum_w) = (e.iter().sum::<f32>(), w.iter().sum::<f32>());
            let top = match limit {
                Some(l) if sum_e > 0.0 => l * (sum_w / sum_e).sqrt(),
                _ => f32::INFINITY,
            };
            let g = out.get_mut(band).unwrap_or_default();
            let mut made = 0.0f32;
            for ((g, &e), &w) in g.iter_mut().zip(e).zip(w) {
                *g = if e > 0.0 {
                    (w / e).sqrt().min(top)
                } else {
                    0.0
                };
                made += e * *g * *g;
            }
            let boost = if made > 0.0 {
                (sum_w / made).sqrt().min(SBR_LIMITER_BOOST)
            } else {
                1.0
            };
            for v in g {
                *v *= boost;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
