//! Enhanced coupling (ETSI TS 102 366, E.2.5): coupling from as low as bin 13, in sub-bands of
//! 6 or 12 bins, each coupled channel's bins rebuilt from the coupling channel's times an
//! amplitude per band. The annex defines amplitudes only: the fields after them for every
//! channel but the first are reserved, and stepped over.

use pieria_core::Error;

use super::spx::Spx;
use crate::bits::Bits;
use crate::side::{Context, invalid};
use crate::state::{Coupling, MAX_FULL};

/// Enhanced coupling sub-bands (table E.2.7), and the bin each starts at (table E.2.9), with
/// the end of the last.
const SUB_BANDS: usize = 22;
const START: [usize; SUB_BANDS + 1] = [
    13, 19, 25, 31, 37, 49, 61, 73, 85, 97, 109, 121, 133, 145, 157, 169, 181, 193, 205, 217, 229,
    241, 253,
];

/// Table E.1.13: the band structure a frame starts with.
const DEFAULT: [bool; SUB_BANDS] = [
    false, false, false, false, false, false, false, false, false, true, false, true, false, true,
    false, true, true, true, false, true, true, true,
];

/// Table E.2.10: each amplitude code's exponent and mantissa; 31 is silence.
const AMPLITUDE_EXPONENT: [i32; 31] = [
    0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7,
];
const AMPLITUDE_MANTISSA: [u8; 4] = [0x1b, 0x17, 0x13, 0x10];

/// The amplitude code `code` stands for (E.2.5.5.1): (mantissa / 32) >> exponent.
pub(crate) fn amplitude(code: u8) -> f32 {
    let Some(&exponent) = AMPLITUDE_EXPONENT.get(usize::from(code)) else {
        return 0.0;
    };
    // The mantissas run 0x20 (code 0 only), then 0x1b, 0x17, 0x13 and 0x10 in turn.
    let mantissa = if code == 0 {
        0x20
    } else {
        AMPLITUDE_MANTISSA
            .get(usize::from((code - 1) % 4))
            .copied()
            .unwrap_or(0)
    };
    f32::from(mantissa) / 32.0 * 2f32.powi(-exponent)
}

/// What enhanced coupling carries from block to block of a frame.
#[derive(Debug, Clone)]
pub(crate) struct Ecpl {
    /// `ecplbegf`, which also places the rematrixing bands (E.2.3.2).
    pub(crate) begf: usize,
    /// The sub-bands coupling starts at and ends before.
    begin: usize,
    end: usize,
    /// `ecplbndstrc` of each sub-band, and the band each is in.
    structure: [bool; SUB_BANDS],
    band_of: [u8; SUB_BANDS],
    bands: usize,
    /// Each channel's amplitude for each band.
    amplitudes: [[f32; SUB_BANDS]; MAX_FULL],
}

impl Default for Ecpl {
    fn default() -> Self {
        Self {
            begf: 0,
            begin: 0,
            end: 0,
            structure: DEFAULT,
            band_of: [0; SUB_BANDS],
            bands: 0,
            amplitudes: [[0.0; SUB_BANDS]; MAX_FULL],
        }
    }
}

impl Ecpl {
    /// Reads the strategy after `ecplinu` and the channels in coupling (`ecplbegf` to
    /// `ecplbndstrc`), and sets `c`'s bins; with spectral extension in use, coupling ends where
    /// it begins.
    pub(crate) fn strategy(
        &mut self,
        r: &mut Bits<'_>,
        c: &mut Coupling,
        spx: &Spx,
    ) -> Result<(), Error> {
        self.begf = r.read(4)? as usize;
        self.begin = match self.begf {
            0..3 => self.begf * 2,
            3..13 => self.begf + 2,
            _ => self.begf * 2 - 10,
        };
        self.end = if !spx.in_use {
            r.read(4)? as usize + 7
        } else if spx.begf < 6 {
            spx.begf + 5
        } else {
            spx.begf * 2
        };
        if self.begin >= self.end || self.end > SUB_BANDS {
            return Err(invalid(r, "enhanced coupling that ends before it begins"));
        }
        if r.flag()? {
            let first = (self.begin + 1).max(9);
            for strc in self.structure.iter_mut().take(self.end).skip(first) {
                *strc = r.flag()?;
            }
        }
        // Sub-bands up to 8, and the first, always start a band (E.1.3.3.19).
        self.bands = 0;
        for sub in self.begin..self.end {
            let joins = sub > self.begin && sub > 8 && self.structure.get(sub) == Some(&true);
            if !joins {
                self.bands += 1;
            }
            if let Some(b) = self.band_of.get_mut(sub) {
                *b = (self.bands - 1) as u8;
            }
        }
        let bin = |sub: usize| START.get(sub).copied().unwrap_or(253);
        c.enhanced = Some((bin(self.begin), bin(self.end)));
        Ok(())
    }

    /// Reads the amplitudes of each coupled channel where the block has them, stepping over the
    /// reserved fields; a channel's first block in coupling has them (`first`).
    pub(crate) fn coordinates(
        &mut self,
        r: &mut Bits<'_>,
        c: &Coupling,
        first: &mut [bool; MAX_FULL],
        cx: &Context,
    ) -> Result<(), Error> {
        r.skip(1)?; // reserved
        let mut lowest = None;
        for ch in 0..cx.full.min(MAX_FULL) {
            let Some(first) = first.get_mut(ch) else {
                continue;
            };
            if !c.channels.get(ch).copied().unwrap_or(false) {
                *first = true;
                continue;
            }
            let later = *lowest.get_or_insert(ch) < ch;
            let (new, reserved) = if *first {
                *first = false;
                (true, later)
            } else {
                (r.flag()?, later && r.flag()?)
            };
            if new && let Some(amplitudes) = self.amplitudes.get_mut(ch) {
                for slot in amplitudes.iter_mut().take(self.bands) {
                    *slot = amplitude(r.byte(5)?);
                }
            }
            if reserved {
                r.skip(9 * (self.bands - 1))?;
            }
            if later {
                r.skip(1)?; // reserved
            }
        }
        Ok(())
    }

    /// The rematrixing bands in 2/0 mode (E.2.3.2).
    pub(crate) fn rematrix_bands(&self) -> usize {
        match self.begf {
            0..3 => self.begf,
            3..5 => 3,
            _ => 4,
        }
    }

    /// Each sub-band's bins and channel `ch`'s amplitude for them.
    pub(crate) fn sub_bands(&self, ch: usize) -> impl Iterator<Item = (usize, usize, f32)> + '_ {
        let amplitudes = self.amplitudes.get(ch).copied().unwrap_or_default();
        (self.begin..self.end).map(move |sub| {
            let band = usize::from(self.band_of.get(sub).copied().unwrap_or(0));
            let bins = |s: usize| START.get(s).copied().unwrap_or(253);
            (
                bins(sub),
                bins(sub + 1),
                amplitudes.get(band).copied().unwrap_or(0.0),
            )
        })
    }
}

#[cfg(test)]
mod tests;
