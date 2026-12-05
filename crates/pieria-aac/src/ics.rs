//! One channel's stream: its window information, sections, scale factors, pulses, TNS filters
//! and quantized spectrum, as `docs/observations/aac-syntax.md` lays them out.

use pieria_core::Error;

use crate::bits::Bits;
use crate::huffman::{books, scale_factor};
use crate::tables;
use crate::tns::Tns;

/// The most bands any rate has, long or short (`tables::LONG`).
pub(crate) const MAX_BANDS: usize = 64;
/// Book 13: noise bands.
pub(crate) const NOISE: u8 = 13;
/// Books 14 and 15: intensity bands, out of phase and in phase.
pub(crate) const INTENSITY_OUT: u8 = 14;
pub(crate) const INTENSITY_IN: u8 = 15;

/// A sample rate's bands and how far TNS reaches in them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rate {
    pub(crate) long: &'static [u16],
    pub(crate) short: &'static [u16],
    pub(crate) tns_long: usize,
    pub(crate) tns_short: usize,
}

impl Rate {
    /// The tables of sample rate index `index`, if both decoders gave them.
    pub(crate) fn new(index: usize) -> Option<Self> {
        Some(Self {
            long: (*tables::LONG.get(index)?)?,
            short: (*tables::SHORT.get(index)?)?,
            tns_long: usize::from(*tables::TNS_LONG.get(index)?),
            tns_short: usize::from(*tables::TNS_SHORT.get(index)?),
        })
    }
}

/// A channel's window information (ics_info).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Info {
    /// 0 long, 1 start, 2 eight short, 3 stop.
    pub(crate) sequence: u8,
    /// 0 sine, 1 Kaiser-Bessel-derived.
    pub(crate) shape: u8,
    pub(crate) max_sfb: usize,
    /// How many windows each group holds; `group_count` of them are used.
    pub(crate) groups: [u8; 8],
    pub(crate) group_count: usize,
}

impl Info {
    /// Whether the frame is eight short windows.
    pub(crate) fn short(&self) -> bool {
        self.sequence == 2
    }

    /// The band edges the frame uses.
    pub(crate) fn bands(&self, rate: &Rate) -> &'static [u16] {
        if self.short() { rate.short } else { rate.long }
    }

    /// Reads ics_info.
    pub(crate) fn read(bits: &mut Bits<'_>, rate: &Rate) -> Result<Self, Error> {
        let _reserved = bits.read(1)?;
        let sequence = bits.read(2)? as u8;
        let shape = bits.read(1)? as u8;
        let mut info = Self {
            sequence,
            shape,
            ..Self::default()
        };
        if info.short() {
            info.max_sfb = bits.read(4)? as usize;
            let grouping = bits.read(7)?;
            info.groups[0] = 1;
            info.group_count = 1;
            for i in (0..7).rev() {
                if grouping >> i & 1 == 1 {
                    if let Some(g) = info.groups.get_mut(info.group_count - 1) {
                        *g += 1;
                    }
                } else if let Some(g) = info.groups.get_mut(info.group_count) {
                    *g = 1;
                    info.group_count += 1;
                }
            }
        } else {
            info.max_sfb = bits.read(6)? as usize;
            info.groups[0] = 1;
            info.group_count = 1;
            if bits.bit()? {
                return Err(bits.unsupported("AAC Main's prediction"));
            }
        }
        if info.max_sfb + 1 > info.bands(rate).len() {
            return Err(bits.invalid("more bands than the rate has"));
        }
        Ok(info)
    }
}

/// A channel: what its stream says, and its spectrum once decoded.
#[derive(Debug, Clone)]
pub(crate) struct Channel {
    pub(crate) info: Info,
    /// The code book of each band, by group.
    pub(crate) books: [[u8; MAX_BANDS]; 8],
    /// Each band's scale factor, intensity position or noise energy, by group.
    pub(crate) values: [[i32; MAX_BANDS]; 8],
    /// Quantized values, then the spectrum: window w of a short frame at 128 w.
    pub(crate) quantized: [i32; 1024],
    pub(crate) spectrum: [f32; 1024],
    /// TNS filters by window.
    pub(crate) tns: Tns,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            info: Info::default(),
            books: [[0; MAX_BANDS]; 8],
            values: [[0; MAX_BANDS]; 8],
            quantized: [0; 1024],
            spectrum: [0.0; 1024],
            tns: Tns::default(),
        }
    }
}

impl Channel {
    /// Reads a channel stream; `common` is a channel pair's shared window information.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        rate: &Rate,
        common: Option<Info>,
    ) -> Result<(), Error> {
        let gain = bits.read(8)? as i32;
        self.info = match common {
            Some(info) => info,
            None => Info::read(bits, rate)?,
        };
        self.sections(bits)?;
        self.scale_factors(bits, gain)?;
        let pulses = self.pulses(bits, rate)?;
        self.tns.read(bits, self.info.short())?;
        if bits.bit()? {
            return Err(bits.unsupported("gain control, of AAC SSR"));
        }
        self.spectral(bits, rate)?;
        if let Some((start, list, n)) = pulses {
            self.add_pulses(bits, start, list.get(..n).unwrap_or_default())?;
        }
        Ok(())
    }

    /// Reads the sections: each group's bands split into runs of one code book.
    fn sections(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let (width, escape) = if self.info.short() { (3, 7) } else { (5, 31) };
        let max = self.info.max_sfb;
        for g in 0..self.info.group_count {
            let row = self.books.get_mut(g).ok_or(bits.invalid("a group"))?;
            let mut band = 0;
            while band < max {
                let book = bits.read(4)? as u8;
                if book == 12 {
                    return Err(bits.invalid("code book 12"));
                }
                let mut n = 0;
                loop {
                    let step = bits.read(width)? as usize;
                    n += step;
                    if step != escape {
                        break;
                    }
                }
                if n == 0 || band + n > max {
                    return Err(bits.invalid("a section past the coded bands"));
                }
                for b in row.iter_mut().skip(band).take(n) {
                    *b = book;
                }
                band += n;
            }
        }
        Ok(())
    }

    /// Reads the scale factors, intensity positions and noise energies: three running values,
    /// each from its own start (`docs/observations/aac-decoding.md`).
    fn scale_factors(&mut self, bits: &mut Bits<'_>, gain: i32) -> Result<(), Error> {
        let (mut sf, mut position, mut noise) = (gain, 0i32, None::<i32>);
        let huffman = &books().scale_factors;
        let max = self.info.max_sfb;
        for (books, values) in self
            .books
            .iter()
            .zip(self.values.iter_mut())
            .take(self.info.group_count)
        {
            for (&book, slot) in books.iter().zip(values.iter_mut()).take(max) {
                let value = match book {
                    0 => 0,
                    INTENSITY_OUT | INTENSITY_IN => {
                        position += scale_factor(huffman.read(bits)?);
                        position
                    }
                    NOISE => {
                        let next = match noise {
                            None => gain + bits.read(9)? as i32 - 256,
                            Some(n) => n + scale_factor(huffman.read(bits)?),
                        };
                        noise = Some(next);
                        next
                    }
                    _ => {
                        sf += scale_factor(huffman.read(bits)?);
                        if !(0..=255).contains(&sf) {
                            return Err(bits.invalid("a scale factor out of range"));
                        }
                        sf
                    }
                };
                if !(-512..=512).contains(&value) {
                    return Err(bits.invalid("an intensity position or noise energy out of range"));
                }
                *slot = value;
            }
        }
        Ok(())
    }

    /// Reads pulse data, if any: the band they start in, (offset, amplitude) pairs, and how
    /// many.
    #[allow(clippy::type_complexity)]
    fn pulses(
        &mut self,
        bits: &mut Bits<'_>,
        rate: &Rate,
    ) -> Result<Option<(usize, [(usize, i32); 4], usize)>, Error> {
        if !bits.bit()? {
            return Ok(None);
        }
        if self.info.short() {
            return Err(bits.invalid("pulses in short windows"));
        }
        let n = bits.read(2)? as usize + 1;
        let band = bits.read(6)? as usize;
        let start = *rate
            .long
            .get(band)
            .ok_or(bits.invalid("pulses past the bands"))?;
        let mut list = [(0, 0); 4];
        for p in list.iter_mut().take(n) {
            *p = (bits.read(5)? as usize, bits.read(4)? as i32);
        }
        Ok(Some((usize::from(start), list, n)))
    }

    /// Adds each pulse's amplitude to its line, away from zero (a zero line goes negative).
    fn add_pulses(
        &mut self,
        bits: &Bits<'_>,
        start: usize,
        list: &[(usize, i32)],
    ) -> Result<(), Error> {
        let mut at = start;
        for &(offset, amplitude) in list {
            at += offset;
            let q = self
                .quantized
                .get_mut(at)
                .ok_or(bits.invalid("a pulse past the frame"))?;
            *q = if *q > 0 {
                *q + amplitude
            } else {
                *q - amplitude
            };
        }
        Ok(())
    }

    /// Reads the spectral data into `quantized`, band by band of each group, each band window
    /// by window within the group.
    fn spectral(&mut self, bits: &mut Bits<'_>, rate: &Rate) -> Result<(), Error> {
        self.quantized = [0; 1024];
        let edges = self.info.bands(rate);
        let stride = if self.info.short() { 128 } else { 0 };
        let mut window = 0;
        let info = self.info;
        for (&size, books) in info.groups.iter().zip(&self.books).take(info.group_count) {
            let size = usize::from(size);
            for (band, &book) in books.iter().enumerate().take(info.max_sfb) {
                if book == 0 || book >= NOISE {
                    continue;
                }
                let (Some(&lo), Some(&hi)) = (edges.get(band), edges.get(band + 1)) else {
                    return Err(bits.invalid("a band past the rate's"));
                };
                for w in window..window + size {
                    let start = w * stride + usize::from(lo);
                    let end = w * stride + usize::from(hi);
                    let lines = self
                        .quantized
                        .get_mut(start..end)
                        .ok_or(bits.invalid("a band past the frame"))?;
                    read_band(bits, book, lines)?;
                }
            }
            window += size;
        }
        Ok(())
    }
}

/// Reads one band's lines with spectral book `book` (1 to 11).
fn read_band(bits: &mut Bits<'_>, book: u8, lines: &mut [i32]) -> Result<(), Error> {
    let (huffman, values) = books()
        .spectral
        .get(usize::from(book) - 1)
        .ok_or(bits.invalid("a code book"))?;
    let dim = if book <= 4 { 4 } else { 2 };
    let unsigned = !matches!(book, 1 | 2 | 5 | 6);
    for chunk in lines.chunks_mut(dim) {
        let symbol = huffman.read(bits)?;
        let v = values.get(symbol).copied().unwrap_or_default();
        // An unsigned book's sign bits, one per non-zero value, read together; the first is
        // the highest.
        let mut signs = 0;
        let mut left = 0;
        if unsigned {
            left = v.iter().filter(|&&x| x != 0).count() as u32;
            signs = bits.read(left)?;
        }
        for (out, &x) in chunk.iter_mut().zip(&v) {
            let mut q = i32::from(x);
            if unsigned && q != 0 {
                left -= 1;
                if signs >> left & 1 == 1 {
                    q = -q;
                }
            }
            *out = q;
        }
        if book == 11 {
            for out in chunk.iter_mut() {
                if out.abs() == 16 {
                    *out = out.signum() * escape(bits)?;
                }
            }
        }
    }
    Ok(())
}

/// Reads book 11's escape: N ones, a zero, N + 4 bits; 2^(N + 4) plus those bits.
fn escape(bits: &mut Bits<'_>) -> Result<i32, Error> {
    let mut n = 0;
    while bits.bit()? {
        n += 1;
        if n > tables::MAX_ESCAPE_ONES {
            return Err(bits.invalid("an escape past 8191"));
        }
    }
    Ok((1 << (n + 4)) + bits.read(n + 4)? as i32)
}

#[cfg(test)]
mod tests;
