//! Turning a channel's coded values into levels, as `docs/observations/aac-sbr-decode.md`
//! measured it: steps across frequency from the band below, across time from the envelope
//! before (the previous frame's last for a frame's first), and a coupled pair's balances.

use std::ops::RangeInclusive;

use super::adjust::Powers;
use super::{Bands, Channel, MAX_BANDS, MAX_ENVELOPES, Payload, Setup};
#[cfg(test)]
use super::{envelope_energy, noise_ratio};
use crate::tables::{SBR_ENERGY_FLOOR, SBR_ENVELOPE_SHIFT, SBR_NOISE_FLOOR_OFFSET};

/// The largest energy ffmpeg takes, 2^29: it reports a larger one as an overflow and gives
/// the band the energy floor instead (`docs/observations/aac-sbr-decode.md`).
const OVERFLOW: f32 = 536_870_912.0;
/// A coupled pair's levels are twice a single channel's before the balance shares them out.
const COUPLED_GAIN: f32 = 2.0;
/// The balance at which a coupled pair's channels share a level equally, in 3 dB steps; twice
/// this in 1.5 dB steps. Noise floor balances are in 3 dB steps under either header.
const CENTRE: f32 = 6.0;

/// The values a channel's steps across time start from: ffmpeg keeps a row of values per
/// envelope of the frame, and per noise envelope, row 0 holding the last frame's last. Each
/// envelope writes its row as far as its bands go; the rest of the row keeps what an earlier
/// frame's envelope at the same place left, which a later envelope of more bands steps from.
/// Before any, every value is 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Previous {
    envelopes: [[i32; MAX_BANDS]; MAX_ENVELOPES + 1],
    high_resolution: bool,
    noise: [[i32; MAX_BANDS]; NOISE_ROWS],
}

/// A frame's noise envelopes, at most two, and the last frame's last.
const NOISE_ROWS: usize = 3;

impl Default for Previous {
    fn default() -> Self {
        Self {
            envelopes: [[0; MAX_BANDS]; MAX_ENVELOPES + 1],
            high_resolution: true,
            noise: [[0; MAX_BANDS]; NOISE_ROWS],
        }
    }
}

/// One channel's values for one frame: each envelope's by band, each noise envelope's by
/// noise band, as numbers of steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Values {
    /// By envelope, then band of the envelope's resolution.
    pub envelopes: [[i32; MAX_BANDS]; MAX_ENVELOPES],
    /// By noise envelope, then noise band.
    pub noise: [[i32; MAX_BANDS]; 2],
}

/// The band of `to` whose span holds band `b` of `from`'s lower edge: how a step across time
/// finds the value it starts from when the resolution changes.
fn matching(from: &[u8], to: &[u8], b: usize) -> usize {
    let Some(&edge) = from.get(b) else { return b };
    to.windows(2)
        .position(|w| {
            w.first().is_some_and(|&lo| lo <= edge) && w.last().is_some_and(|&hi| edge < hi)
        })
        .unwrap_or(b)
}

impl Default for Values {
    fn default() -> Self {
        Self {
            envelopes: [[0; MAX_BANDS]; MAX_ENVELOPES],
            noise: [[0; MAX_BANDS]; 2],
        }
    }
}

impl Previous {
    /// Decodes `channel`'s values with the bands of `bands`, and keeps each envelope's and
    /// noise envelope's values for the steps across time that follow, out of range or not.
    #[cfg(test)]
    pub fn decode(&mut self, channel: &Channel, bands: &Bands) -> Values {
        let mut out = Values::default();
        self.envelopes(channel, bands, i32::MIN..=i32::MAX, &mut out);
        self.noise(channel, bands, i32::MIN..=i32::MAX, &mut out);
        out
    }

    /// Decodes the envelopes' values into `out`, keeping each in its row, as ffmpeg reads them:
    /// it stops at the first value out of `range`, which stays in its row with those before
    /// it, and then neither copies the last row for the next frame nor goes on. Returns
    /// whether every value was in range. The resolution the next frame steps from is the
    /// grid's last either way (`docs/observations/aac-sbr-decode.md`).
    pub fn envelopes(
        &mut self,
        channel: &Channel,
        bands: &Bands,
        range: RangeInclusive<i32>,
        out: &mut Values,
    ) -> bool {
        let grid = &channel.grid;
        let (high, low) = (bands.high(), bands.low());
        let envelopes = grid.envelopes.min(MAX_ENVELOPES);
        let mut taken = true;
        for e in 0..envelopes {
            let resolution = grid.high_resolution.get(e).copied().unwrap_or(false);
            let (edges, before) = if resolution { (high, low) } else { (low, high) };
            let count = edges.len().saturating_sub(1).min(MAX_BANDS);
            let coded = channel.envelopes.get(e).copied().unwrap_or([0; MAX_BANDS]);
            let time = channel.envelope_time.get(e).copied().unwrap_or(false);
            let row = self.envelopes.get(e).copied().unwrap_or([0; MAX_BANDS]);
            let mut below = 0;
            for b in 0..count {
                let step = i32::from(coded.get(b).copied().unwrap_or_default());
                let v = if time {
                    let from = if resolution == self.high_resolution {
                        b
                    } else {
                        matching(edges, before, b)
                    };
                    row.get(from).copied().unwrap_or_default() + step
                } else if b == 0 {
                    step
                } else {
                    below + step
                };
                below = v;
                if let Some(o) = out.envelopes.get_mut(e).and_then(|o| o.get_mut(b)) {
                    *o = v;
                }
                if let Some(to) = self.envelopes.get_mut(e + 1).and_then(|r| r.get_mut(b)) {
                    *to = v;
                }
                if !range.contains(&v) {
                    taken = false;
                    break;
                }
            }
            self.high_resolution = resolution;
            if !taken {
                break;
            }
        }
        self.high_resolution = last_resolution(channel);
        if taken
            && let (Some(last), Some(first)) = (
                self.envelopes.get(envelopes).copied(),
                self.envelopes.first_mut(),
            )
        {
            *first = last;
        }
        taken
    }

    /// Decodes the noise floors' values into `out` and their rows, as [`Previous::envelopes`]
    /// does the envelopes'.
    pub fn noise(
        &mut self,
        channel: &Channel,
        bands: &Bands,
        range: RangeInclusive<i32>,
        out: &mut Values,
    ) -> bool {
        let count = bands.noise().len().saturating_sub(1).min(MAX_BANDS);
        let noise_envelopes = channel.grid.noise_envelopes().min(NOISE_ROWS - 1);
        for q in 0..noise_envelopes {
            let coded = channel.noise.get(q).copied().unwrap_or([0; MAX_BANDS]);
            let time = channel.noise_time.get(q).copied().unwrap_or(false);
            let row = self.noise.get(q).copied().unwrap_or([0; MAX_BANDS]);
            let mut below = 0;
            for b in 0..count {
                let step = i32::from(coded.get(b).copied().unwrap_or_default());
                let v = if time {
                    row.get(b).copied().unwrap_or_default() + step
                } else if b == 0 {
                    step
                } else {
                    below + step
                };
                below = v;
                if let Some(o) = out.noise.get_mut(q).and_then(|n| n.get_mut(b)) {
                    *o = v;
                }
                if let Some(to) = self.noise.get_mut(q + 1).and_then(|r| r.get_mut(b)) {
                    *to = v;
                }
                if !range.contains(&v) {
                    return false;
                }
            }
        }
        let last = self.noise.get(noise_envelopes).copied();
        if let (Some(last), Some(first)) = (last, self.noise.first_mut()) {
            *first = last;
        }
        true
    }

    /// Takes the resolution of `channel`'s last envelope as the one the next frame steps
    /// from: what a refused frame whose values weren't reached leaves.
    pub fn take_resolution(&mut self, channel: &Channel) {
        self.high_resolution = last_resolution(channel);
    }
}

/// The resolution of a channel's last envelope.
fn last_resolution(channel: &Channel) -> bool {
    let grid = &channel.grid;
    let last = grid.envelopes.min(MAX_ENVELOPES).saturating_sub(1);
    grid.high_resolution.get(last).copied().unwrap_or(false)
}

/// Decodes each channel's values, keeping them for the steps across time that follow, in the
/// order ffmpeg reads them: a coupled pair channel by channel, envelopes then noise floors;
/// otherwise every channel's envelopes, then every channel's noise floors. ffmpeg takes
/// envelope levels from 0 to 127 and noise floors from 0 to 30; in a coupled pair's second
/// channel, balances from 0 to 63 and noise floor balances from 0 to 15. It stops at the
/// first value out of range, refusing the frame: what it read until then stays
/// ([`Previous::envelopes`]). Returns the values and whether every one was taken.
pub fn read_values(
    previous: &mut [Previous; 2],
    payload: &Payload,
    bands: &Bands,
) -> ([Values; 2], bool) {
    let mut values = [Values::default(); 2];
    let order = if payload.coupled {
        [(0, true), (0, false), (1, true), (1, false)]
    } else {
        [(0, true), (1, true), (0, false), (1, false)]
    };
    for (c, envelopes) in order.into_iter().filter(|&(c, _)| c < payload.count) {
        let (Some(p), Some(v), Some(channel)) = (
            previous.get_mut(c),
            values.get_mut(c),
            payload.channels.get(c),
        ) else {
            continue;
        };
        let second = payload.coupled && c == 1;
        let taken = if envelopes {
            p.envelopes(channel, bands, 0..=if second { 63 } else { 127 }, v)
        } else {
            p.noise(channel, bands, 0..=if second { 15 } else { 30 }, v)
        };
        if !taken {
            return (values, false);
        }
    }
    (values, true)
}

/// The levels one channel's envelopes ask for: each envelope's energy by band, each noise
/// envelope's Q by noise band.
#[derive(Debug, Clone, Copy)]
pub struct Levels {
    /// By envelope, then band.
    pub energies: [[f32; MAX_BANDS]; MAX_ENVELOPES],
    /// By noise envelope, then noise band.
    pub ratios: [[f32; MAX_BANDS]; 2],
}

impl Levels {
    const ZERO: Self = Self {
        energies: [[0.0; MAX_BANDS]; MAX_ENVELOPES],
        ratios: [[0.0; MAX_BANDS]; 2],
    };
}

/// Whether a channel's envelopes are in 3 dB steps: as the header says, except a fixed grid's
/// single envelope, which is in 1.5 dB steps.
fn three_db(channel: &Channel, setup: &Setup) -> bool {
    let grid = &channel.grid;
    setup.header.three_db && !(grid.class == 0 && grid.envelopes == 1)
}

/// A single channel's levels, or a pair's coded apart, from its own values.
pub fn own(values: &Values, channel: &Channel, setup: &Setup) -> Levels {
    let three_db = three_db(channel, setup);
    let powers = Powers::get();
    let mut out = Levels::ZERO;
    for (to, from) in out.energies.iter_mut().zip(&values.envelopes) {
        for (e, &v) in to.iter_mut().zip(from) {
            *e = powers.energy(v.clamp(0, 255) as u8, three_db);
            if *e > OVERFLOW {
                *e = SBR_ENERGY_FLOOR;
            }
        }
    }
    for (to, from) in out.ratios.iter_mut().zip(&values.noise) {
        for (q, &v) in to.iter_mut().zip(from) {
            *q = powers.ratio(v.clamp(0, 255) as u8);
        }
    }
    out
}

/// The share of a coupled pair's level channel `c` takes at balance exponent `pan`: the
/// first channel's over the second's is 2^pan.
fn share(pan: f32, c: usize) -> f32 {
    let r = pan.exp2();
    if c == 0 {
        r / (1.0 + r)
    } else {
        1.0 / (1.0 + r)
    }
}

/// Channel `c`'s levels in a coupled pair, from the first channel's values and the second's
/// balances: each step of balance moves the first channel's energy over the second's by a
/// factor of 2 in 1.5 dB steps and 4 in 3 dB steps (noise floors always 4).
pub fn coupled(
    first: &Values,
    second: &Values,
    c: usize,
    channel: &Channel,
    setup: &Setup,
) -> Levels {
    let step = if three_db(channel, setup) { 1.0 } else { 0.5 };
    let mut out = Levels::ZERO;
    for ((to, levels), balances) in out
        .energies
        .iter_mut()
        .zip(&first.envelopes)
        .zip(&second.envelopes)
    {
        for ((e, &v), &b) in to.iter_mut().zip(levels).zip(balances) {
            let pan = 2.0 * step * (b as f32 - CENTRE / step);
            let energy = COUPLED_GAIN * (v as f32 * step - SBR_ENVELOPE_SHIFT as f32).exp2();
            // The pair's level overflows as a single channel's does, before it's shared, and
            // the floor taken instead is shared out, without the pair's factor 2.
            let energy = if energy > OVERFLOW {
                SBR_ENERGY_FLOOR
            } else {
                energy
            };
            *e = energy * share(pan, c);
        }
    }
    for ((to, floors), balances) in out.ratios.iter_mut().zip(&first.noise).zip(&second.noise) {
        for ((q, &v), &b) in to.iter_mut().zip(floors).zip(balances) {
            let pan = 2.0 * (b as f32 - CENTRE);
            let ratio = (SBR_NOISE_FLOOR_OFFSET as f32 - v as f32).exp2();
            *q = COUPLED_GAIN * ratio * share(pan, c);
        }
    }
    out
}

#[cfg(test)]
mod tests;
