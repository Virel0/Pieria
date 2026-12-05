//! E-AC-3's steps after the mantissas that AC-3 doesn't have: enhanced coupling's decoupling
//! (E.2.5.5) and spectral extension's synthesis (E.2.6.4).

use super::Blocks;
use crate::mantissa;
use crate::side::Context;
use crate::state::{CPL, MAX_FULL};

/// Spectral extension's noise: zero mean and unit variance (E.2.6.4.2.4), uniform from −√3 to
/// √3, from the frame's dither generator.
const NOISE: f32 = 1.732_050_8 / 0.707;

impl Blocks<'_> {
    /// Rebuilds each coupled channel's bins from the coupling channel and its amplitudes, with
    /// dither for zero-bit coupling mantissas where the channel asks for it, as `decouple` does.
    pub(super) fn enhanced_decouple(&mut self, cx: &Context) {
        let Some((_, x)) = &self.eac3 else { return };
        let s = &*self.state;
        if !s.coupling.in_use {
            return;
        }
        let Some(cpl) = s.sets.get(CPL) else { return };
        let (coefficients, rest) = self.coefficients.split_at_mut(CPL);
        let Some(source) = rest.first() else { return };
        let dither = self.options.dither;
        for (ch, out) in coefficients
            .iter_mut()
            .enumerate()
            .take(cx.full.min(MAX_FULL))
        {
            if !s.coupling.channels.get(ch).copied().unwrap_or(false) {
                continue;
            }
            let dithered = dither && s.dither.get(ch).copied().unwrap_or(false);
            for (start, end, amplitude) in x.ecpl.sub_bands(ch) {
                for bin in start..end {
                    let bap = cpl.bap.get(bin).copied().unwrap_or(0);
                    let value = if bap == 0 && dithered {
                        let e = cpl.exponents.get(bin).copied().unwrap_or(0);
                        self.dither.next() * mantissa::scale(e)
                    } else {
                        source.get(bin).copied().unwrap_or(0.0)
                    };
                    if let Some(slot) = out.get_mut(bin) {
                        *slot = value * amplitude;
                    }
                }
            }
        }
    }

    /// Makes the bins above the spectral extension begin frequency of each channel that uses
    /// it.
    pub(super) fn spectral_extension(&mut self, cx: &Context) {
        let Some((audfrm, x)) = &self.eac3 else {
            return;
        };
        if !x.spx.in_use {
            return;
        }
        let dither = &mut self.dither;
        let mut noise = || dither.next() * NOISE;
        for (ch, tc) in self
            .coefficients
            .iter_mut()
            .enumerate()
            .take(cx.full.min(MAX_FULL))
        {
            if x.spx.has(ch) {
                let attenuation = audfrm.spx_attenuation.get(ch).copied().flatten();
                x.spx.synthesize(ch, attenuation, tc, &mut noise);
            }
        }
    }
}

#[cfg(test)]
mod tests;
