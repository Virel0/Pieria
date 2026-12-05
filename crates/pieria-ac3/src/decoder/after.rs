//! A block's coefficients after the mantissas: decoupling (6.4), rematrixing (6.5) and
//! dynamic range (6.7).

use super::{Blocks, REMATRIX_EDGES};
use crate::mantissa;
use crate::side::Context;
use crate::state::{CPL, MAX_FULL};

impl Blocks<'_> {
    /// Rebuilds each coupled channel's bins from the coupling channel and its coordinates,
    /// adding dither for zero-bit coupling mantissas where the channel asks for it, and inverting
    /// the right channel's bands whose phase flag is set.
    pub(super) fn decouple(&mut self, cx: &Context) {
        let s = &*self.state;
        let c = &s.coupling;
        if !c.in_use {
            return;
        }
        let (start, end) = c.bins();
        let Some(cpl) = s.sets.get(CPL) else { return };
        let (coefficients, rest) = self.coefficients.split_at_mut(CPL);
        let Some(source) = rest.first() else { return };
        let dither = self.options.dither;
        for (ch, out) in coefficients
            .iter_mut()
            .enumerate()
            .take(cx.full.min(MAX_FULL))
        {
            if !c.channels.get(ch).copied().unwrap_or(false) {
                continue;
            }
            let dithered = dither && s.dither.get(ch).copied().unwrap_or(false);
            let coordinates = c.coordinates.get(ch).copied().unwrap_or_default();
            for (sub, bins) in (start..end).step_by(12).enumerate().take(c.sub_bands) {
                let band = usize::from(c.band_of.get(sub).copied().unwrap_or(0));
                let mut factor = coordinates.get(band).copied().unwrap_or(0.0);
                if cx.acmod == 2 && ch == 1 && c.phase.get(band).copied().unwrap_or(false) {
                    factor = -factor;
                }
                let range = bins..bins + 12;
                let slots = out.get_mut(range.clone()).unwrap_or_default();
                let values = source.get(range.clone()).unwrap_or_default();
                let baps = cpl.bap.get(range.clone()).unwrap_or_default();
                let exponents = cpl.exponents.get(range).unwrap_or_default();
                for (((slot, &v), &bap), &e) in
                    slots.iter_mut().zip(values).zip(baps).zip(exponents)
                {
                    let v = if bap == 0 && dithered {
                        self.dither.next() * mantissa::scale(e)
                    } else {
                        v
                    };
                    *slot = v * factor;
                }
            }
        }
    }

    /// Turns sum and difference back into left and right in the bands whose flag is set, up to
    /// where coupling starts or the narrower channel ends.
    pub(super) fn rematrix(&mut self) {
        let s = &*self.state;
        let limit = if s.coupling.in_use {
            s.coupling.bins().0
        } else {
            let end = |ch: usize| s.sets.get(ch).map_or(0, |set| set.end);
            end(0).min(end(1))
        };
        let [left, right, ..] = &mut *self.coefficients;
        for (band, _) in s.rematrix.iter().enumerate().filter(|(_, on)| **on) {
            let lo = REMATRIX_EDGES.get(band).copied().unwrap_or(0);
            let hi = REMATRIX_EDGES
                .get(band + 1)
                .copied()
                .unwrap_or(0)
                .min(limit);
            let pairs = left
                .get_mut(lo..hi.max(lo))
                .unwrap_or_default()
                .iter_mut()
                .zip(right.get_mut(lo..hi.max(lo)).unwrap_or_default());
            for (l, r) in pairs {
                (*l, *r) = (*l + *r, *l - *r);
            }
        }
    }

    /// Scales each channel by its gain: `dynrng` (`dynrng2` for dual mono's second channel), or
    /// `compr` when heavy compression is asked for and the frame has it.
    pub(super) fn dynamic_range(&mut self, cx: &Context) {
        let o = self.options;
        let own: [f32; 2] = std::array::from_fn(|i| {
            let heavy = self.header.compr.get(i).copied().flatten();
            match heavy {
                Some(code) if o.heavy_compression => compr_gain(code),
                _ => {
                    let code = self.state.dynrng.get(i).copied().unwrap_or(0);
                    let gain = dynrng_gain(code);
                    // Cuts are never scaled past their full size, as ffmpeg does it.
                    let scale = if gain < 1.0 {
                        o.dynamic_range.min(1.0)
                    } else {
                        o.dynamic_range
                    };
                    gain.powf(scale)
                }
            }
        });
        let gains = match &self.imposed {
            Some(imposed) => imposed.get(cx.block).copied().unwrap_or([1.0; 2]),
            None => own,
        };
        if let Some(slot) = self.applied.get_mut(cx.block) {
            *slot = gains;
        }
        for (ch, out) in self.coefficients.iter_mut().enumerate() {
            let gain = if cx.acmod == 0 && ch == 1 {
                gains[1]
            } else {
                gains[0]
            };
            if gain != 1.0 {
                out.iter_mut().for_each(|v| *v *= gain);
            }
        }
    }
}

/// The gain `dynrng` stands for (6.7.2.2): a 3-bit signed shift and a 5-bit fraction with a
/// leading one, `2^(X + 1) · 0.1Y` in binary.
pub(super) fn dynrng_gain(code: u8) -> f32 {
    let x = i32::from(code as i8 >> 5);
    let y = f32::from(code & 31);
    2f32.powi(x + 1) * (32.0 + y) / 64.0
}

/// The gain `compr` stands for (6.7.3.2): a 4-bit signed shift and a 4-bit fraction.
pub(super) fn compr_gain(code: u8) -> f32 {
    let x = i32::from(code as i8 >> 4);
    let y = f32::from(code & 15);
    2f32.powi(x + 1) * (16.0 + y) / 32.0
}

#[cfg(test)]
mod tests;
