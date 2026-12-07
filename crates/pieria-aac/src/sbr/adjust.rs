//! How SBR scales its copies of the core to the energies the envelopes ask for and adds its
//! noise, as `docs/observations/aac-sbr-adjust.md` and `docs/observations/aac-sbr-noise.md`
//! measured it: one gain and one noise level per subband and envelope, held by a limiter over
//! bands of the range, then smoothed over slots; the noise drawn from a fixed table; and the
//! sinusoids the envelopes flag (`docs/observations/aac-sbr-sinusoids.md`).

use std::ops::Range;

use super::qmf::{Complex, SUBBANDS};
use super::{Bands, MAX_EDGES, Patches};
use crate::tables::{
    SBR_ENERGY_FLOOR, SBR_ENVELOPE_SHIFT, SBR_LIMITER_BOOST, SBR_LIMITER_OCTAVES, SBR_LIMITS,
    SBR_NOISE, SBR_NOISE_FLOOR_OFFSET, SBR_SMOOTHING,
};

/// The slots before the current one that smoothing draws on.
const HISTORY: usize = 4;
/// The largest gain a copy takes, limiter or not (`docs/observations/aac-sbr-decode.md`).
const GAIN_CAP: f32 = 1e5;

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

/// Q for a noise floor value: the noise takes Q / (1 + Q) of each subband's energy.
pub fn noise_ratio(value: u8) -> f32 {
    (SBR_NOISE_FLOOR_OFFSET as f32 - f32::from(value)).exp2()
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
#[derive(Debug, Clone, Default)]
pub struct Envelope<'a> {
    /// The slots it covers.
    pub slots: Range<usize>,
    /// Whether its bands are the high-resolution ones, else the low-resolution ones.
    pub high_resolution: bool,
    /// The energy each band asks for ([`envelope_energy`]), lowest band first.
    pub energies: &'a [f32],
    /// Q of each noise floor band ([`noise_ratio`]), lowest first, from the noise envelope
    /// over these slots.
    pub noise: &'a [f32],
    /// For each high-resolution band, lowest first, whether it holds a sinusoid over these
    /// slots; empty for none.
    pub sinusoids: &'a [bool],
    /// Whether the frame's pointer marks this envelope as a transient: its copies take the
    /// noise's share, it adds no noise and its gains aren't smoothed.
    pub transient: bool,
}

/// One envelope's gains, noise levels and sinusoid levels, before smoothing. A subband with
/// a sinusoid keeps its noise level here, for the smoothing, but adds no noise.
#[derive(Debug, Clone, Copy)]
struct Levels {
    gains: [f32; SUBBANDS],
    noise: [f32; SUBBANDS],
    sines: [f32; SUBBANDS],
}

impl Levels {
    const SILENT: Self = Self {
        gains: [0.0; SUBBANDS],
        noise: [0.0; SUBBANDS],
        sines: [0.0; SUBBANDS],
    };
}

/// What a subband asks of its envelope: the energy, its copy's energy and Q; whether a
/// sinusoid is in its envelope band, and whether it carries one.
#[derive(Debug, Clone, Copy, Default)]
struct Target {
    wanted: f32,
    energy: f32,
    ratio: f32,
    tonal: bool,
    sinusoid: bool,
}

/// A sinusoid's value at slot l of a frame in subband t, over its level: -(j (-1)^t)^l.
fn turn(t: usize, l: usize) -> (f32, f32) {
    let s = if t.is_multiple_of(2) { 1.0 } else { -1.0 };
    match l % 4 {
        0 => (-1.0, 0.0),
        1 => (0.0, -s),
        2 => (1.0, 0.0),
        _ => (0.0, s),
    }
}

/// Scales the copies in SBR's range and adds the noise, frame after frame.
#[derive(Debug, Clone)]
pub struct Adjuster {
    settings: AdjustSettings,
    bands: Bands,
    limiter: Limiter,
    /// The gains and noise levels of the last `HISTORY` slots, the latest first.
    history: [Levels; HISTORY],
    /// No slot made yet: the history takes the first slot's levels.
    fresh: bool,
    /// The noise table entry the range's first subband reads at the next slot.
    index: usize,
    /// How far the sinusoids have turned at the next slot, in quarter turns.
    phase: usize,
}

impl Adjuster {
    /// An adjuster for the range `bands` and `patches` fill, before any frame: at the stream's
    /// start, or after a header that changes the bands (start, stop, crossover, frequency
    /// scale, alter scale or noise bands), which starts the noise table and the smoothing
    /// again.
    pub fn new(bands: &Bands, patches: &Patches, settings: AdjustSettings) -> Self {
        Self {
            settings,
            bands: *bands,
            limiter: Limiter::new(bands, patches, settings.limiter_bands),
            history: [Levels::SILENT; HISTORY],
            fresh: true,
            index: 0,
            phase: 0,
        }
    }

    /// The limiter bands in use.
    pub fn limiter(&self) -> &Limiter {
        &self.limiter
    }

    /// Takes a header's new gain settings for the same bands: the noise table and the
    /// smoothing go on where they were.
    pub fn set_settings(&mut self, patches: &Patches, settings: AdjustSettings) {
        self.limiter = Limiter::new(&self.bands, patches, settings.limiter_bands);
        self.settings = settings;
    }

    /// How far the sinusoids have turned, in quarter turns.
    pub fn phase(&self) -> usize {
        self.phase
    }

    /// Sets how far the sinusoids have turned: a header that starts the adjustment again
    /// doesn't stop them turning.
    pub fn set_phase(&mut self, phase: usize) {
        self.phase = phase % 4;
    }

    /// Moves the noise table on by `slots` slots that no envelope covers.
    pub fn skip(&mut self, slots: usize) {
        let width = usize::from(self.bands.end()).saturating_sub(usize::from(self.bands.first()));
        self.index = (self.index + width * (slots % SBR_NOISE.len())) % SBR_NOISE.len();
        self.phase = (self.phase + slots) % 4;
    }

    /// Scales SBR's range of one frame's subbands, which hold the copies, by each envelope's
    /// gains, and adds its noise and sinusoids.
    pub fn frame(&mut self, slots: &mut [[Complex; SUBBANDS]], envelopes: &[Envelope<'_>]) {
        let count = slots.len();
        let (first, end) = (
            usize::from(self.bands.first()),
            usize::from(self.bands.end()),
        );
        let width = end.saturating_sub(first);
        for envelope in envelopes {
            let levels = self.levels(slots, envelope);
            let span = envelope.slots.start.min(count)..envelope.slots.end.min(count);
            for slot in slots.get_mut(span).unwrap_or_default() {
                if self.fresh {
                    self.history = [levels; HISTORY];
                    self.fresh = false;
                }
                for t in first..end {
                    // A transient's gains aren't smoothed, and it adds no noise.
                    let (g, n) = if envelope.transient {
                        (
                            levels.gains.get(t).copied().unwrap_or_default(),
                            levels.noise.get(t).copied().unwrap_or_default(),
                        )
                    } else {
                        self.smoothed(&levels, t)
                    };
                    let sine = levels.sines.get(t).copied().unwrap_or_default();
                    let n = if envelope.transient { 0.0 } else { n };
                    let (mut ar, mut ai) = if sine > 0.0 {
                        let (r, i) = turn(t, self.phase);
                        (r * sine, i * sine)
                    } else {
                        let entry = (self.index + t - first) % SBR_NOISE.len();
                        let [r, i] = SBR_NOISE.get(entry).copied().unwrap_or_default();
                        (r * n, i * n)
                    };
                    if let Some(x) = slot.get_mut(t) {
                        ar += x.re * g;
                        ai += x.im * g;
                        (x.re, x.im) = (ar, ai);
                    }
                }
                self.index = (self.index + width) % SBR_NOISE.len();
                self.phase = (self.phase + 1) % 4;
                self.history.rotate_right(1);
                if let Some(latest) = self.history.first_mut() {
                    *latest = levels;
                }
            }
        }
    }

    /// Subband t's gain and noise level at the slot `levels` holds, smoothed over the slots
    /// before it when smoothing is on.
    fn smoothed(&self, levels: &Levels, t: usize) -> (f32, f32) {
        let now = (
            levels.gains.get(t).copied().unwrap_or_default(),
            levels.noise.get(t).copied().unwrap_or_default(),
        );
        if !self.settings.smoothing {
            return now;
        }
        let (first, past) = SBR_SMOOTHING.split_at(1);
        let w = first.first().copied().unwrap_or(1.0);
        let (mut g, mut n) = (w * now.0, w * now.1);
        for (w, h) in past.iter().zip(&self.history) {
            g += w * h.gains.get(t).copied().unwrap_or_default();
            n += w * h.noise.get(t).copied().unwrap_or_default();
        }
        (g, n)
    }

    /// What each subband of the range asks of one envelope.
    fn targets(
        &self,
        slots: &[[Complex; SUBBANDS]],
        envelope: &Envelope<'_>,
    ) -> [Target; SUBBANDS] {
        let count = slots.len();
        let edges = if envelope.high_resolution {
            self.bands.high()
        } else {
            self.bands.low()
        };
        let span = slots
            .get(envelope.slots.start.min(count)..envelope.slots.end.min(count))
            .unwrap_or_default();
        let n = span.len().max(1) as f32;
        let mut out = [Target::default(); SUBBANDS];
        // A flagged high-resolution band's sinusoid sits in its middle subband.
        for (pair, _) in self
            .bands
            .high()
            .windows(2)
            .zip(envelope.sinusoids)
            .filter(|&(_, &on)| on)
        {
            let &[lo, hi] = pair else { continue };
            if let Some(x) = out.get_mut((usize::from(lo) + usize::from(hi)) / 2) {
                x.sinusoid = true;
            }
        }
        for (b, pair) in edges.windows(2).enumerate() {
            let &[lo, hi] = pair else { continue };
            let band = usize::from(lo)..usize::from(hi);
            let asked = envelope.energies.get(b).copied().unwrap_or_default();
            let all = out.get_mut(band.clone()).unwrap_or_default();
            let tonal = all.iter().any(|x| x.sinusoid);
            for x in all {
                x.tonal = tonal;
            }
            for t in band.clone() {
                let e = span
                    .iter()
                    .map(|s| s.get(t).map_or(0.0, |x| x.re * x.re + x.im * x.im))
                    .sum::<f32>();
                if let Some(to) = out.get_mut(t) {
                    to.energy = e / n;
                    to.wanted = asked;
                }
            }
            if !self.settings.interpolation {
                // One energy for the band: the mean over all its subbands, copied or not.
                let all = out.get_mut(band).unwrap_or_default();
                let mean = all.iter().map(|x| x.energy).sum::<f32>() / all.len().max(1) as f32;
                for x in all {
                    x.energy = mean;
                }
            }
        }
        for (q, pair) in self.bands.noise().windows(2).enumerate() {
            let &[lo, hi] = pair else { continue };
            let ratio = envelope.noise.get(q).copied().unwrap_or_default();
            for x in out
                .get_mut(usize::from(lo)..usize::from(hi))
                .unwrap_or_default()
            {
                x.ratio = ratio;
            }
        }
        out
    }

    /// One envelope's gain, noise level and sinusoid level for each subband of the range,
    /// before smoothing. Each limiter band holds its gains to its limit, the noise held with
    /// them, then raises all three together until it carries the energy asked for.
    fn levels(&self, slots: &[[Complex; SUBBANDS]], envelope: &Envelope<'_>) -> Levels {
        let targets = self.targets(slots, envelope);
        let limit = SBR_LIMITS
            .get(usize::from(self.settings.limiter_gains))
            .copied();
        let mut out = Levels::SILENT;
        for pair in self.limiter.edges().windows(2) {
            let &[lo, hi] = pair else { continue };
            let band = usize::from(lo)..usize::from(hi);
            let x = targets.get(band.clone()).unwrap_or_default();
            let sum_w = x.iter().map(|x| x.wanted).sum::<f32>();
            let sum_e = x.iter().map(|x| x.energy).sum::<f32>();
            let top = match limit {
                Some(l) if sum_e > 0.0 => l * (sum_w / sum_e).sqrt(),
                _ => f32::INFINITY,
            };
            // However much the envelope asks, no gain goes past GAIN_CAP.
            let top = top.min(GAIN_CAP);
            let gains = out.gains.get_mut(band.clone()).unwrap_or_default();
            let noise = out.noise.get_mut(band.clone()).unwrap_or_default();
            let sines = out.sines.get_mut(band).unwrap_or_default();
            let mut made = 0.0f32;
            for (((g, n), s), x) in gains
                .iter_mut()
                .zip(noise.iter_mut())
                .zip(&mut *sines)
                .zip(x)
            {
                // In an envelope band with a sinusoid, the copies take the noise's share.
                // A transient's copies take the noise's share too, outside bands with a
                // sinusoid; its noise level is kept for the smoothing that follows.
                let ratio = if envelope.transient && !x.tonal {
                    0.0
                } else {
                    x.ratio
                };
                let copied = if x.tonal { ratio } else { 1.0 };
                let free =
                    (x.wanted * copied / ((x.energy + SBR_ENERGY_FLOOR) * (1.0 + ratio))).sqrt();
                *g = free.min(top);
                let share = if free > 0.0 { *g / free } else { 0.0 };
                *n = (x.wanted * x.ratio / (1.0 + x.ratio)).sqrt() * share;
                made += x.energy * *g * *g;
                if x.sinusoid {
                    // The sinusoid takes the noise's place; the limiter doesn't hold it.
                    *s = (x.wanted / (1.0 + x.ratio)).sqrt();
                    made += *s * *s;
                } else if !envelope.transient {
                    made += *n * *n;
                }
            }
            let boost = if made > 0.0 {
                (sum_w / made).sqrt().min(SBR_LIMITER_BOOST)
            } else {
                1.0
            };
            for v in gains
                .iter_mut()
                .chain(noise.iter_mut())
                .chain(sines.iter_mut())
            {
                *v *= boost;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
