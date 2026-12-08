//! How SBR scales its copies of the core to the energies the envelopes ask for and adds its
//! noise, as `docs/observations/aac-sbr-adjust.md` and `docs/observations/aac-sbr-noise.md`
//! measured it: one gain and one noise level per subband and envelope, held by a limiter over
//! bands of the range, then smoothed over slots; the noise drawn from a fixed table; and the
//! sinusoids the envelopes flag (`docs/observations/aac-sbr-sinusoids.md`).

use std::ops::Range;

use super::qmf::{Complex, MAX_SLOTS, SUBBANDS};
use super::{Bands, Patches};
use crate::tables::{
    SBR_ENERGY_FLOOR, SBR_ENVELOPE_SHIFT, SBR_LIMITER_BOOST, SBR_LIMITS, SBR_NOISE,
    SBR_NOISE_FLOOR_OFFSET, SBR_SMOOTHING,
};

/// The slots before the current one that smoothing draws on.
const HISTORY: usize = 4;
/// Places in the levels ffmpeg keeps by slot: the history, then a frame's slots.
const POSITIONS: usize = HISTORY + MAX_SLOTS;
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

/// Each subband's gain and noise level at one slot.
type Smoothed = ([f32; SUBBANDS], [f32; SUBBANDS]);

/// `levels` by subband counted from `first`.
fn shifted(levels: &[f32; SUBBANDS], first: usize) -> [f32; SUBBANDS] {
    let mut out = [0.0; SUBBANDS];
    for (to, from) in out.iter_mut().zip(levels.iter().skip(first)) {
        *to = *from;
    }
    out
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

/// Scales the copies in SBR's range and adds the noise, frame after frame.
#[derive(Debug, Clone)]
pub struct Adjuster {
    settings: AdjustSettings,
    bands: Bands,
    limiter: Limiter,
    /// The gains and noise levels smoothing starts a frame from, the oldest first, by
    /// subband counted from the range's first.
    history: [Smoothed; HISTORY],
    /// Each slot's gains and noise levels where ffmpeg keeps them: with smoothing on, a
    /// frame's slot l at `HISTORY + l` after its history; with it off, at l
    /// (`docs/observations/aac-sbr-decode.md`).
    positions: Positions,
    /// No slot made yet since the bands were set: the history takes the first slot's levels,
    /// if smoothing is on then.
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
            history: [([0.0; SUBBANDS], [0.0; SUBBANDS]); HISTORY],
            positions: Positions::new(),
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

    /// Goes on from `old`, the adjuster of the bands before: the sinusoids keep turning, and
    /// the smoothing keeps its history, which counts subbands from the range's first
    /// (`docs/observations/aac-sbr-decode.md`).
    pub fn continue_from(&mut self, old: &Self) {
        self.phase = old.phase;
        self.history = old.history;
        self.positions.clone_from(&old.positions);
    }

    /// Scales SBR's range of one frame's subbands, which hold the copies, by each envelope's
    /// gains, and adds its noise and sinusoids.
    pub fn frame(&mut self, slots: &mut [[Complex; SUBBANDS]], envelopes: &[Envelope<'_>]) {
        self.frame_on::<false>(slots, envelopes);
    }

    /// [`Adjuster::frame`] inlined into its caller; where `WIDE`, a caller compiled for AVX2
    /// (`crate::simd`), the loops it keeps out of line take AVX2 too.
    #[inline(always)]
    pub(crate) fn frame_on<const WIDE: bool>(
        &mut self,
        slots: &mut [[Complex; SUBBANDS]],
        envelopes: &[Envelope<'_>],
    ) {
        let count = slots.len();
        let (first, end) = (
            usize::from(self.bands.first()),
            usize::from(self.bands.end()),
        );
        let width = end.saturating_sub(first);
        let smoothing = self.settings.smoothing;
        let offset = if smoothing { HISTORY } else { 0 };
        let (start, stop) = match (envelopes.first(), envelopes.last()) {
            (Some(a), Some(b)) => (a.slots.start.min(count), b.slots.end.min(count)),
            _ => (0, 0),
        };
        let turns: [[[f32; 2]; SUBBANDS]; 4] = std::array::from_fn(|l| {
            std::array::from_fn(|t| {
                let (r, i) = turn(t, l);
                [r, i]
            })
        });
        let (mut gains, mut noise) = ([0.0f32; SUBBANDS], [0.0f32; SUBBANDS]);
        for (e, envelope) in envelopes.iter().enumerate() {
            let levels = self.levels(slots, envelope);
            let made = (shifted(&levels.gains, first), shifted(&levels.noise, first));
            if e == 0 {
                if self.fresh {
                    self.history = [made; HISTORY];
                }
                self.fresh = false;
                if smoothing {
                    for (j, from) in (start..).zip(&self.history) {
                        self.positions.set(j..j + 1, from);
                    }
                }
            }
            let span = envelope.slots.start.min(count)..envelope.slots.end.min(count);
            // The slots read only the places before their own, so the envelope's places can
            // all take its levels first.
            let places = offset + span.start..offset + span.end;
            self.positions.set(places, &made);
            for (l, slot) in (span.start..).zip(slots.get_mut(span).unwrap_or_default()) {
                // A transient's gains aren't smoothed, and it adds no noise.
                let (g, n) = if envelope.transient {
                    (&levels.gains, &[0.0; SUBBANDS])
                } else if smoothing {
                    self.smooth(&levels, l, (&mut gains, &mut noise));
                    (&gains, &noise)
                } else {
                    (&levels.gains, &levels.noise)
                };
                let turns = turns.get(self.phase).unwrap_or(&[[0.0; 2]; SUBBANDS]);
                let range = first..end;
                adjust::<WIDE>(slot, range, (g, n, &levels.sines), self.index, turns);
                self.index = (self.index + width) % SBR_NOISE.len();
                self.phase = (self.phase + 1) % 4;
            }
        }
        // The next frame's history is what sits past this frame's end, smoothing on or off.
        for (j, to) in (stop..POSITIONS).zip(self.history.iter_mut()) {
            if let Some(from) = self.positions.get(j) {
                *to = *from;
            }
        }
    }

    /// Each subband's gain and noise level of the range at slot `l`, whose levels `levels`
    /// holds, smoothed over the slots before it, into `gains` and `noise`.
    #[inline(always)]
    fn smooth(
        &self,
        levels: &Levels,
        l: usize,
        (gains, noise): (&mut [f32; SUBBANDS], &mut [f32; SUBBANDS]),
    ) {
        let (now, past) = SBR_SMOOTHING.split_at(1);
        let w = now.first().copied().unwrap_or(1.0);
        let range = usize::from(self.bands.first())..usize::from(self.bands.end());
        let (Some(gains), Some(noise)) =
            (gains.get_mut(range.clone()), noise.get_mut(range.clone()))
        else {
            return;
        };
        let given = levels.gains.get(range.clone()).unwrap_or_default();
        let given_noise = levels.noise.get(range).unwrap_or_default();
        for ((g, n), (&lg, &ln)) in gains
            .iter_mut()
            .zip(noise.iter_mut())
            .zip(given.iter().zip(given_noise))
        {
            (*g, *n) = (w * lg, w * ln);
        }
        for (i, &w) in past.iter().enumerate() {
            let Some((g_then, n_then)) = self.positions.get(HISTORY + l - 1 - i) else {
                continue;
            };
            let in_range = gains.iter_mut().zip(noise.iter_mut());
            for ((g, n), (g_then, n_then)) in in_range.zip(g_then.iter().zip(n_then)) {
                *g += w * g_then;
                *n += w * n_then;
            }
        }
    }

    /// What each subband of the range asks of one envelope.
    #[inline(always)]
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
        // Each subband's energy over the envelope's slots, added slot by slot from -0 as
        // `Iterator::sum` adds, so that the slots are read in order.
        let mut energy = [-0.0f32; SUBBANDS];
        let reach = match (edges.first(), edges.last()) {
            (Some(&lo), Some(&hi)) => usize::from(lo)..usize::from(hi),
            _ => 0..0,
        };
        let reached = energy.get_mut(reach.clone()).unwrap_or_default();
        for row in span {
            let row = row.get(reach.clone()).unwrap_or_default();
            for (e, x) in reached.iter_mut().zip(row) {
                *e += x.re * x.re + x.im * x.im;
            }
        }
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
            let energies = energy.get(band.clone()).unwrap_or_default();
            for (to, e) in out
                .get_mut(band.clone())
                .unwrap_or_default()
                .iter_mut()
                .zip(energies)
            {
                to.energy = e / n;
                to.wanted = asked;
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
    #[inline(always)]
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
            // Where nothing is made (a transient's silent copies), the boost is at its top.
            let boost = if made > 0.0 {
                (sum_w / made).sqrt().min(SBR_LIMITER_BOOST)
            } else {
                SBR_LIMITER_BOOST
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

mod limiter;
mod positions;
mod powers;
pub(crate) mod slot;

pub use limiter::Limiter;
use positions::Positions;
pub(super) use powers::Powers;
use slot::{adjust, turn};

#[cfg(test)]
mod before;

#[cfg(test)]
mod tests;
