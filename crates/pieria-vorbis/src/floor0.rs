//! Floor 0 (Vorbis I, 6): a line spectral pair filter's response on a Bark-scale map, coded as
//! an amplitude and the filter's coefficients. No current encoder writes it, but the
//! specification keeps it.

use pieria_core::Error;

use crate::bits::{Bits, ilog};
use crate::codebook::Codebook;
use crate::floor::Decoded;
use crate::setup::{invalid, short};

/// Floor 0's description (Vorbis I, 6.2.1).
#[derive(Debug, Clone)]
pub(crate) struct Floor0 {
    order: usize,
    rate: u32,
    bark_map_size: u32,
    amplitude_bits: u32,
    amplitude_offset: u32,
    books: Vec<usize>,
}

impl Floor0 {
    pub(crate) fn read(b: &mut Bits<'_>, books: &[Codebook]) -> Result<Self, Error> {
        let order = b.read(8).ok_or(short())? as usize;
        let rate = b.read(16).ok_or(short())?;
        let bark_map_size = b.read(16).ok_or(short())?;
        let amplitude_bits = b.read(6).ok_or(short())?;
        let amplitude_offset = b.read(8).ok_or(short())?;
        let count = b.read(4).ok_or(short())? + 1;
        let mut list = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let n = b.read(8).ok_or(short())? as usize;
            if !books.get(n).is_some_and(Codebook::has_values) {
                return Err(invalid(
                    "a Vorbis floor 0 naming a codebook without vectors",
                ));
            }
            list.push(n);
        }
        if order == 0 || rate == 0 || bark_map_size == 0 || amplitude_bits == 0 {
            return Err(invalid("a Vorbis floor 0 of no order, rate or size"));
        }
        Ok(Self {
            order,
            rate,
            bark_map_size,
            amplitude_bits,
            amplitude_offset,
            books: list,
        })
    }

    /// Reads a packet's amplitude and coefficients for a channel (Vorbis I, 6.2.2) into
    /// `coefficients`, the amplitude first. The packet ending is taken as an unused floor, as
    /// the specification says for floor 0; a book number past the list makes the packet
    /// undecodable.
    pub(crate) fn decode(
        &self,
        b: &mut Bits<'_>,
        books: &[Codebook],
        coefficients: &mut Vec<f32>,
    ) -> Result<Decoded, Error> {
        coefficients.clear();
        let Some(amplitude) = b.read(self.amplitude_bits) else {
            return Ok(Decoded::Unused);
        };
        if amplitude == 0 {
            return Ok(Decoded::Unused);
        }
        let Some(number) = b.read(ilog(self.books.len() as u32)) else {
            return Ok(Decoded::Unused);
        };
        let book = self
            .books
            .get(number as usize)
            .and_then(|&n| books.get(n))
            .ok_or(invalid("a Vorbis floor 0 book number past its list"))?;
        coefficients.push(amplitude as f32);
        let mut last = 0.0f32;
        while coefficients.len() <= self.order {
            let Some(entry) = book.entry(b) else {
                return Ok(Decoded::Unused);
            };
            let vector = book.vector(entry);
            for &v in vector {
                coefficients.push(v + last);
            }
            last = vector.last().map_or(last, |&v| v + last);
        }
        coefficients.truncate(self.order + 1);
        Ok(Decoded::Used)
    }

    /// Multiplies `spectrum`, the first half of a block of twice its length, by the curve of
    /// the amplitude and coefficients `decoded` holds (Vorbis I, 6.2.3).
    pub(crate) fn apply(&self, decoded: &[f32], spectrum: &mut [f32]) {
        let Some((&amplitude, coefficients)) = decoded.split_first() else {
            return;
        };
        let n = spectrum.len();
        let bark = |x: f64| {
            13.1 * (0.00074 * x).atan() + 2.24 * (0.000_000_018_5 * x * x).atan() + 0.0001 * x
        };
        let size = f64::from(self.bark_map_size);
        let scale = size / bark(0.5 * f64::from(self.rate));
        let map = |i: usize| -> i64 {
            let x = f64::from(self.rate) * i as f64 / (2.0 * n as f64);
            ((bark(x) * scale).floor() as i64).min(i64::from(self.bark_map_size) - 1)
        };
        let cosines: Vec<f64> = coefficients.iter().map(|&c| f64::from(c).cos()).collect();
        let max = f64::from((1u32 << self.amplitude_bits.min(31)) - 1);
        let offset = f64::from(self.amplitude_offset);
        let mut i = 0;
        while i < n {
            let condition = map(i);
            let w = std::f64::consts::PI * condition as f64 / size;
            let cw = w.cos();
            let product = |start: usize| {
                cosines
                    .iter()
                    .skip(start)
                    .step_by(2)
                    .fold(1.0, |p, &c| p * 4.0 * (c - cw) * (c - cw))
            };
            let (p, q) = if self.order % 2 == 1 {
                ((1.0 - cw * cw) / 4.0 * product(1), 0.25 * product(0))
            } else {
                ((1.0 - cw) / 2.0 * product(1), (1.0 + cw) / 2.0 * product(0))
            };
            let value = (0.115_129_25
                * (f64::from(amplitude) * offset / max / (p + q).sqrt() - offset))
                .exp() as f32;
            while i < n && map(i) == condition {
                if let Some(s) = spectrum.get_mut(i) {
                    *s *= value;
                }
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
