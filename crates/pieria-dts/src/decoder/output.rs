//! From decoded subband samples to PCM: sum and difference decoding (C.3.5), the synthesis
//! filter bank (C.3.6), the LFE channel's interpolation (C.3.7) and dynamic range control.

use super::{Decoder, Ranges, pairs};
use crate::filter::BANDS;
use crate::header::Header;
use crate::layout::Layout;
use pieria_headers::dts_uhd::channel::{LFE1, LFE2};

/// What the synthesis filter bank's output is multiplied by to put full scale at 1: C.3.6 leaves
/// its `rScale` open, and 2^−15.5 is where ffmpeg's decoder puts it
/// (`docs/observations/dts-decoding.md`).
pub(super) const SCALE: f32 = (1.0 / (32768.0 * std::f64::consts::SQRT_2)) as f32;
/// What the LFE channel's interpolated samples are multiplied by: they are 24-bit PCM (C.3.7).
const LFE_SCALE: f32 = 1.0 / (1 << 23) as f32;

impl Decoder {
    /// Undoes sum and difference coding of the front and surround pairs, in place.
    pub(super) fn sum_difference(&mut self, h: &Header) {
        let (front, surround) = pairs(h.core.amode);
        let coded = [(h.sum_front, front), (h.sum_surround, surround)];
        for (a, b) in coded
            .into_iter()
            .filter_map(|(on, pair)| pair.filter(|_| on))
        {
            let (Some(left), Some(right)) = (self.subbands.get(a), self.subbands.get(b)) else {
                continue;
            };
            let (mut left, mut right) = (*left, *right);
            for (l, r) in left.iter_mut().flatten().zip(right.iter_mut().flatten()) {
                (*l, *r) = (*l + *r, *l - *r);
            }
            if let Some(x) = self.subbands.get_mut(a) {
                *x = left;
            }
            if let Some(x) = self.subbands.get_mut(b) {
                *x = right;
            }
        }
    }

    /// Runs each channel's subband samples through its filter bank, and the LFE channel's
    /// through its interpolation, into the planar output.
    pub(super) fn synthesize(&mut self, h: &Header, layout: Layout) {
        let len = h.blocks * BANDS;
        self.samples.clear();
        self.samples.resize(len * self.speakers.len(), 0.0);
        let mut slots = layout.slots();
        for ch in 0..h.channels {
            let (Some(slot), Some(bands), Some(bank)) = (
                slots.next(),
                self.subbands.get(ch),
                self.synthesis.get_mut(ch),
            ) else {
                continue;
            };
            let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len) else {
                continue;
            };
            bank.run(&self.modulation, h.perfect, bands, SCALE, out);
        }
        if h.lff > 0
            && let Some(slot) = slots.next()
            && let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len)
        {
            let factor = if h.lff == 1 { 128 } else { 64 };
            self.lfe.run(factor, &self.decimated, out);
            for x in out.iter_mut() {
                *x *= LFE_SCALE;
            }
        }
    }
}

impl Decoder {
    /// The LFE channel's samples at the core's rate, for a frame X96 doubles the rate of.
    pub(super) fn lfe_alone(&mut self, h: &Header) -> Vec<f32> {
        let mut out = vec![0.0; h.blocks * BANDS];
        if h.lff > 0 {
            let factor = if h.lff == 1 { 128 } else { 64 };
            self.lfe.run(factor, &self.decimated, &mut out);
            for x in &mut out {
                *x *= LFE_SCALE;
            }
        }
        out
    }
}

impl Decoder {
    /// Applies the frame's dynamic range coefficients, as the host asks, to every output
    /// channel but the LFE channels: the core's and the extensions' alike, once their downmixes
    /// are undone, so that the gain is the same on every channel and the undoing exact; `len`
    /// samples a channel, `per_slot` of them a subband slot.
    pub(super) fn range_control(&mut self, ranges: &Ranges, len: usize, per_slot: usize) {
        let scale = self.options.dynamic_range;
        for (&speaker, out) in self
            .speakers
            .iter()
            .zip(self.samples.chunks_mut(len.max(1)))
        {
            if speaker & (LFE1 | LFE2) == 0 {
                range_control_by(scale, ranges, out, per_slot);
            }
        }
    }
}

/// Applies each subframe's dynamic range coefficient to a primary channel's samples, `scale`
/// of it in decibels, at the core's rate.
#[cfg(test)]
fn range_control(scale: f32, ranges: &Ranges, out: &mut [f32]) {
    range_control_by(scale, ranges, out, BANDS);
}

/// Applies each subframe's dynamic range coefficient to a channel's samples, `scale` of it in
/// decibels, `per_slot` samples a subband slot: 32 at the core's rate, 64 at twice it.
fn range_control_by(scale: f32, ranges: &Ranges, out: &mut [f32], per_slot: usize) {
    if scale == 0.0 {
        return;
    }
    for &(at, slots, range) in ranges.0.iter().take(ranges.1) {
        let Some(index) = range else { continue };
        // D.4: index 0 is −31.75 dB, 127 is 0 dB, in steps of 0.25 dB.
        let db = (f32::from(index) - 127.0) * 0.25 * scale;
        let gain = 10f32.powf(db / 20.0);
        for x in out.iter_mut().skip(at * per_slot).take(slots * per_slot) {
            *x *= gain;
        }
    }
}

#[cfg(test)]
mod tests;
