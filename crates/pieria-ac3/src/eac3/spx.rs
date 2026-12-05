//! Spectral extension (ETSI TS 102 366, E.2.6): a channel's bins above the spectral extension
//! begin frequency aren't sent but made, by copying lower bins up band by band, blending them
//! with noise and scaling each band to the energy the encoder measured.

use pieria_core::Error;

use crate::allocation::BINS;
use crate::bits::Bits;
use crate::side::{Context, invalid};
use crate::state::MAX_FULL;

/// Sub-bands of table E.2.11: 0 to 16, and 17, the end of the last.
const SUB_BANDS: usize = 18;

/// Table E.1.10: the band structure a frame starts with.
const DEFAULT: [bool; SUB_BANDS] = [
    false, false, false, false, false, false, false, false, true, false, true, false, true, false,
    true, false, true, false,
];

/// Table E.2.12: the notch filter's first three values by `spxattencod`, as printed; the last
/// two mirror the first two.
const ATTENUATION: [[f64; 3]; 32] = [
    [0.954_841_604, 0.911_722_489, 0.870_550_563],
    [0.911_722_489, 0.831_237_896, 0.757_858_283],
    [0.870_550_563, 0.757_858_283, 0.659_753_955],
    [0.831_237_896, 0.690_956_440, 0.574_349_177],
    [0.793_700_526, 0.629_960_525, 0.500_000_000],
    [0.757_858_283, 0.574_349_177, 0.435_275_282],
    [0.723_634_619, 0.523_647_061, 0.378_929_142],
    [0.690_956_440, 0.477_420_802, 0.329_876_978],
    [0.659_753_955, 0.435_275_282, 0.287_174_589],
    [0.629_960_525, 0.396_850_263, 0.250_000_000],
    [0.601_512_518, 0.361_817_309, 0.217_637_641],
    [0.574_349_177, 0.329_876_978, 0.189_464_571],
    [0.548_412_490, 0.300_756_259, 0.164_938_489],
    [0.523_647_061, 0.274_206_245, 0.143_587_294],
    [0.500_000_000, 0.250_000_000, 0.125_000_000],
    [0.477_420_802, 0.227_930_622, 0.108_818_820],
    [0.455_861_244, 0.207_809_474, 0.094_732_285],
    [0.435_275_282, 0.189_464_571, 0.082_469_244],
    [0.415_618_948, 0.172_739_110, 0.071_793_647],
    [0.396_850_263, 0.157_490_131, 0.062_500_000],
    [0.378_929_142, 0.143_587_294, 0.054_409_410],
    [0.361_817_309, 0.130_911_765, 0.047_366_143],
    [0.345_478_220, 0.119_355_200, 0.041_234_622],
    [0.329_876_978, 0.108_818_820, 0.035_896_824],
    [0.314_980_262, 0.099_212_566, 0.031_250_000],
    [0.300_756_259, 0.090_454_327, 0.027_204_705],
    [0.287_174_589, 0.082_469_244, 0.023_683_071],
    [0.274_206_245, 0.075_189_065, 0.020_617_311],
    [0.261_823_531, 0.068_551_561, 0.017_948_412],
    [0.250_000_000, 0.062_500_000, 0.015_625_000],
    [0.238_710_401, 0.056_982_656, 0.013_602_353],
    [0.227_930_622, 0.051_952_369, 0.011_841_536],
];

/// The first bin of spectral extension sub-band `sub` (table E.2.11's `spxbandtable`).
fn start(sub: usize) -> usize {
    25 + 12 * sub
}

/// What spectral extension carries from block to block of a frame.
#[derive(Debug, Clone)]
pub(crate) struct Spx {
    /// `spxinu`, and `chinspx` of each channel.
    pub(crate) in_use: bool,
    pub(crate) channels: [bool; MAX_FULL],
    /// `spxbegf`, which also places the end of coupling (E.2.3.1) and the rematrixing bands.
    pub(crate) begf: usize,
    /// The sub-bands copying starts from (`spxstrtf`), synthesis starts at and ends before.
    copy: usize,
    begin: usize,
    end: usize,
    /// `spxbndstrc` of each sub-band, and the bands it makes: how many, and each one's bins.
    structure: [bool; SUB_BANDS],
    bands: usize,
    sizes: [usize; SUB_BANDS],
    /// `firstspxcos` of each channel.
    first: [bool; MAX_FULL],
    /// Each channel's coordinate for each band, the factor of 32 of E.2.6.4.3 included, and its
    /// blending factors for noise and for the copied bins.
    coordinates: [[f32; SUB_BANDS]; MAX_FULL],
    blend: [[(f32, f32); SUB_BANDS]; MAX_FULL],
}

impl Default for Spx {
    fn default() -> Self {
        Self {
            in_use: false,
            channels: [false; MAX_FULL],
            begf: 0,
            copy: 0,
            begin: 0,
            end: 0,
            structure: DEFAULT,
            bands: 0,
            sizes: [0; SUB_BANDS],
            first: [true; MAX_FULL],
            coordinates: [[0.0; SUB_BANDS]; MAX_FULL],
            blend: [[(0.0, 1.0); SUB_BANDS]; MAX_FULL],
        }
    }
}

impl Spx {
    /// The first bin spectral extension makes, where channels using it end.
    pub(crate) fn begin_bin(&self) -> usize {
        start(self.begin)
    }

    /// Whether channel `ch` uses spectral extension in this block.
    pub(crate) fn has(&self, ch: usize) -> bool {
        self.in_use && self.channels.get(ch).copied().unwrap_or(false)
    }

    /// Reads the strategy (`spxstre` to `spxbndstrc`); a block other than 0 may keep the last.
    pub(crate) fn strategy(&mut self, r: &mut Bits<'_>, cx: &Context) -> Result<(), Error> {
        if cx.block != 0 && !r.flag()? {
            return Ok(());
        }
        self.in_use = r.flag()?;
        if !self.in_use {
            self.channels = [false; MAX_FULL];
            self.first = [true; MAX_FULL];
            return Ok(());
        }
        for (ch, slot) in self.channels.iter_mut().enumerate() {
            *slot = ch < cx.full && (cx.acmod == 1 || r.flag()?);
        }
        self.copy = r.read(2)? as usize;
        self.begf = r.read(3)? as usize;
        let endf = r.read(3)? as usize;
        self.begin = if self.begf < 6 {
            self.begf + 2
        } else {
            self.begf * 2 - 3
        };
        self.end = if endf < 3 { endf + 5 } else { endf * 2 + 3 };
        if self.copy >= self.begin || self.begin >= self.end {
            return Err(invalid(
                r,
                "spectral extension bands that end before they begin",
            ));
        }
        if r.flag()? {
            for strc in self
                .structure
                .iter_mut()
                .take(self.end)
                .skip(self.begin + 1)
            {
                *strc = r.flag()?;
            }
        }
        self.bands = 1;
        self.sizes = [0; SUB_BANDS];
        if let Some(first) = self.sizes.first_mut() {
            *first = 12;
        }
        for sub in self.begin + 1..self.end {
            if !self.structure.get(sub).copied().unwrap_or(false) {
                self.bands += 1;
            }
            if let Some(size) = self.sizes.get_mut(self.bands - 1) {
                *size += 12;
            }
        }
        Ok(())
    }

    /// Reads each channel's coordinates where the block has them (E.2.6.3), and works out its
    /// blending factors (E.2.6.4.2.1); a channel's first block in spectral extension has them.
    pub(crate) fn coordinates(&mut self, r: &mut Bits<'_>, cx: &Context) -> Result<(), Error> {
        if !self.in_use {
            return Ok(());
        }
        for ch in 0..cx.full.min(MAX_FULL) {
            let first = self.first.get_mut(ch);
            if !self.channels.get(ch).copied().unwrap_or(false) {
                if let Some(first) = first {
                    *first = true;
                }
                continue;
            }
            let new = match first {
                Some(first) if *first => {
                    *first = false;
                    true
                }
                _ => r.flag()?,
            };
            if new {
                self.channel_coordinates(r, ch)?;
            }
        }
        Ok(())
    }

    fn channel_coordinates(&mut self, r: &mut Bits<'_>, ch: usize) -> Result<(), Error> {
        let offset = r.read(5)? as f32 / 32.0; // spxblnd
        let master = 3 * r.read(2)? as i32;
        let (Some(coordinates), Some(blend)) =
            (self.coordinates.get_mut(ch), self.blend.get_mut(ch))
        else {
            return Ok(());
        };
        let end = start(self.end) as f32;
        let mut bin = start(self.begin);
        let bands = self.sizes.iter().zip(coordinates.iter_mut().zip(blend));
        for (&size, (coordinate, blend)) in bands.take(self.bands) {
            let exponent = r.read(4)? as i32;
            let mantissa = r.read(2)? as f32;
            let value = if exponent == 15 {
                mantissa / 4.0
            } else {
                (mantissa + 4.0) / 8.0
            };
            *coordinate = value * 2f32.powi(5 - exponent - master);
            let ratio = ((bin as f32 + 0.5 * size as f32) / end - offset).clamp(0.0, 1.0);
            *blend = (ratio.sqrt(), (1.0 - ratio).sqrt());
            bin += size;
        }
        Ok(())
    }

    /// Makes channel `ch`'s bins from the begin frequency to the end one (E.2.6.4): copies
    /// lower bins up, measures each band's energy, applies the notch filter of `attenuation`
    /// at the border and where the copying wraps, blends in `noise` (unit variance) and scales.
    pub(crate) fn synthesize(
        &self,
        ch: usize,
        attenuation: Option<u8>,
        tc: &mut [f32; BINS],
        noise: &mut impl FnMut() -> f32,
    ) {
        let (copy_start, copy_end) = (start(self.copy), start(self.begin));
        let mut wraps = [false; SUB_BANDS];
        let mut copy = copy_start;
        let mut insert = copy_end;
        for (&size, wrap) in self.sizes.iter().zip(&mut wraps).take(self.bands) {
            if copy + size > copy_end {
                copy = copy_start;
                *wrap = true;
            }
            for _ in 0..size {
                if copy == copy_end {
                    copy = copy_start;
                }
                let value = tc.get(copy).copied().unwrap_or(0.0);
                if let Some(slot) = tc.get_mut(insert) {
                    *slot = value;
                }
                insert += 1;
                copy += 1;
            }
        }
        let mut energy = [0f32; SUB_BANDS];
        let mut bin = copy_end;
        for (&size, rms) in self.sizes.iter().zip(&mut energy).take(self.bands) {
            let band = tc.get(bin..bin + size).unwrap_or_default();
            *rms = (band.iter().map(|v| v * v).sum::<f32>() / size as f32).sqrt();
            bin += size;
        }
        if let Some(notch) = attenuation.and_then(|c| ATTENUATION.get(usize::from(c))) {
            notch_filter(
                tc,
                notch,
                copy_end,
                self.sizes.get(..self.bands).unwrap_or_default(),
                &wraps,
            );
        }
        let coordinates = self.coordinates.get(ch).copied().unwrap_or_default();
        let blend = self.blend.get(ch).copied().unwrap_or_default();
        let mut bin = copy_end;
        let bands = self
            .sizes
            .iter()
            .zip(&energy)
            .zip(coordinates.iter().zip(&blend));
        for ((&size, &rms), (&coordinate, &(noisy, signal))) in bands.take(self.bands) {
            let scale = rms * noisy;
            for slot in tc.get_mut(bin..bin + size).unwrap_or_default() {
                *slot = (*slot * signal + noise() * scale) * coordinate;
            }
            bin += size;
        }
    }
}

/// The notch of E.2.6.4.2.3: five bins centred on the first bin of the extension, and on the
/// first of each band where the copying wrapped.
fn notch_filter(
    tc: &mut [f32; BINS],
    notch: &[f64; 3],
    begin: usize,
    sizes: &[usize],
    wraps: &[bool; SUB_BANDS],
) {
    let [a, b, c] = notch.map(|v| v as f32);
    let gains = [a, b, c, b, a];
    let mut border = begin;
    for (band, &size) in sizes.iter().enumerate() {
        if band == 0 || wraps.get(band).copied().unwrap_or(false) {
            let bins = tc.get_mut(border.saturating_sub(2)..border + 3);
            for (slot, gain) in bins.unwrap_or_default().iter_mut().zip(gains) {
                *slot *= gain;
            }
        }
        border += size;
    }
}

#[cfg(test)]
mod tests;
