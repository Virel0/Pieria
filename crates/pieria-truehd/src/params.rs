//! The decoding parameters a block header updates, and their defaults after a restart. No free
//! document lays out the block header; its fields, their order and widths, and what each does
//! were learned by observation (`docs/observations/truehd-decoding.md`): every field read here
//! was confirmed by streams that parse to their segment's last word and decode bit-exact, and
//! by crafted blocks that ffmpeg's decoder, run as a black box, decoded as predicted.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::restart::{MAX_CHANNELS, Restart};

/// The most coefficients a prediction filter, or the two together, may have.
pub(crate) const MAX_ORDER: usize = 8;
/// The most primitive matrices the 4-bit count allows.
pub(crate) const MAX_MATRICES: usize = 15;
/// The most inputs a matrix may take: every channel, and two dither channels.
pub(crate) const MAX_INPUTS: usize = MAX_CHANNELS + 2;
/// The most bits a sample's coded part may take.
const MAX_LSBS: u32 = 24;

/// For each channel, the residuals an IIR filter's state gives, most recent first, where a
/// block header gave one.
pub(crate) type States = [Option<[i32; MAX_ORDER]>; MAX_CHANNELS];

/// Which parameters a block header may carry (bits of `Params::presence`).
mod presence {
    pub(super) const BLOCK_SIZE: u8 = 0x80;
    pub(super) const MATRIX: u8 = 0x40;
    pub(super) const OUTPUT_SHIFT: u8 = 0x20;
    pub(super) const QUANT_STEP: u8 = 0x10;
    pub(super) const FIR: u8 = 0x08;
    pub(super) const IIR: u8 = 0x04;
    pub(super) const OFFSET: u8 = 0x02;
    pub(super) const PRESENCE: u8 = 0x01;
}

/// A primitive matrix: it replaces channel `out` by a sum of all the channels times
/// coefficients with 14 fractional bits, rounded down to the channel's quantisation step, plus
/// a bypassed bit or noise (US 6,611,212, figure 8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Matrix {
    /// The channel it changes.
    pub(crate) out: usize,
    /// Whether each sample of the block brings a bit that is added after rounding.
    pub(crate) bypass: bool,
    /// The coefficients: one per matrix channel, then, in substreams with dither, two for the
    /// dither channels.
    pub(crate) coeffs: [i32; MAX_INPUTS],
    /// In substreams without dither, how far the noise is shifted up; 0 adds none.
    pub(crate) noise_shift: u32,
}

/// A prediction filter: coefficients with `shift` fractional bits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) order: usize,
    pub(crate) shift: u32,
    pub(crate) coeffs: [i32; MAX_ORDER],
}

/// One channel's parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Channel {
    /// The filter on past samples.
    pub(crate) fir: Filter,
    /// The filter on past residuals.
    pub(crate) iir: Filter,
    /// Added to each coded value.
    pub(crate) offset: i32,
    /// The Huffman codebook, 1 to 3, or 0 for none.
    pub(crate) codebook: u8,
    /// How many bits each sample's coded part takes below its Huffman code, the quantisation
    /// step's included.
    pub(crate) lsbs: u32,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            fir: Filter::default(),
            iir: Filter::default(),
            offset: 0,
            codebook: 0,
            lsbs: MAX_LSBS,
        }
    }
}

/// A substream's decoding parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Params {
    /// Which parameters block headers carry.
    pub(crate) presence: u8,
    /// Samples per channel in a block.
    pub(crate) block_size: usize,
    /// The primitive matrices, applied in this order.
    pub(crate) matrices: [Matrix; MAX_MATRICES],
    pub(crate) matrix_count: usize,
    /// How far each matrix channel is shifted up at the end.
    pub(crate) output_shift: [u32; MAX_CHANNELS],
    /// Each channel's quantisation step, as a power of two.
    pub(crate) quant_step: [u32; MAX_CHANNELS],
    pub(crate) channels: [Channel; MAX_CHANNELS],
}

impl Default for Params {
    /// The parameters after a restart (observed: blocks of 8 samples, 24 bits per sample with
    /// no codebook, no matrices, filters or shifts).
    fn default() -> Self {
        Self {
            presence: 0xFF,
            block_size: 8,
            matrices: [Matrix::default(); MAX_MATRICES],
            matrix_count: 0,
            output_shift: [0; MAX_CHANNELS],
            quant_step: [0; MAX_CHANNELS],
            channels: [Channel::default(); MAX_CHANNELS],
        }
    }
}

impl Params {
    /// The matrices in use.
    pub(crate) fn matrices(&self) -> &[Matrix] {
        self.matrices.get(..self.matrix_count).unwrap_or_default()
    }

    /// Reads a block header from bit `at` of `data` into these parameters, for a substream
    /// whose restart header is `restart` and whose access units hold `frame` samples, and says
    /// where it ends. The IIR states it gives go in `states`.
    pub(crate) fn read(
        &mut self,
        data: &[u8],
        at: u64,
        restart: &Restart,
        frame: usize,
        states: &mut States,
    ) -> Result<u64, Error> {
        let mut r = BitReader::new(data);
        r.skip_bits(at)?;
        if self.presence & presence::PRESENCE != 0 && r.read_bit()? {
            self.presence = r.read_bits(8)? as u8;
        }
        if self.has(presence::BLOCK_SIZE, &mut r)? {
            let size = r.read_bits(9)? as usize;
            if size == 0 || size > frame {
                return Err(invalid("a TrueHD block size out of range"));
            }
            self.block_size = size;
        }
        if self.has(presence::MATRIX, &mut r)? {
            self.read_matrices(&mut r, restart)?;
        }
        if self.has(presence::OUTPUT_SHIFT, &mut r)? {
            let mut shifts = [0; MAX_CHANNELS];
            for shift in shifts.iter_mut().take(restart.max_matrix_channel + 1) {
                let value = sign(r.read_bits(4)?, 4);
                // Negative shifts were never observed; ffmpeg leaves the samples as they were.
                // Refused before any shift is kept.
                *shift = u32::try_from(value).map_err(|_| Error::Unsupported {
                    at: 0,
                    what: "a negative TrueHD output shift",
                })?;
            }
            self.output_shift = shifts;
        }
        if self.has(presence::QUANT_STEP, &mut r)? {
            for step in self.quant_step.iter_mut().take(restart.max_channel + 1) {
                *step = r.read_bits(4)? as u32;
            }
        }
        for ch in restart.min_channel..=restart.max_channel {
            if r.read_bit()? {
                let state = states.get_mut(ch).ok_or(invalid("a TrueHD channel"))?;
                self.read_channel(&mut r, ch, state)?;
            }
            // Without a codebook, a quantisation step above the bits leaves no bits to read
            // (observed); with one, ffmpeg refuses it.
            let channel = self.channels.get(ch).ok_or(invalid("a TrueHD channel"))?;
            let step = self.quant_step.get(ch).copied().unwrap_or(0);
            if step > channel.lsbs && channel.codebook != 0 {
                return Err(invalid(
                    "a TrueHD quantisation step above the sample's bits",
                ));
            }
        }
        Ok(r.position())
    }

    /// Whether the header carries the parameter `bit` stands for: it may, and its flag says so.
    fn has(&self, bit: u8, r: &mut BitReader<'_>) -> Result<bool, Error> {
        Ok(self.presence & bit != 0 && r.read_bit()?)
    }

    /// Reads the primitive matrices.
    fn read_matrices(&mut self, r: &mut BitReader<'_>, restart: &Restart) -> Result<(), Error> {
        let count = r.read_bits(4)? as usize;
        let inputs = restart.max_matrix_channel + 1 + if restart.dither { 2 } else { 0 };
        for matrix in self.matrices.iter_mut().take(count) {
            let out = r.read_bits(4)? as usize;
            let frac_bits = r.read_bits(4)? as u32;
            if out > restart.max_matrix_channel || frac_bits > 14 {
                return Err(invalid("a TrueHD matrix out of range"));
            }
            matrix.out = out;
            matrix.bypass = r.read_bit()?;
            for coeff in matrix.coeffs.iter_mut().take(inputs) {
                *coeff = if r.read_bit()? {
                    let value = sign(r.read_bits(frac_bits + 2)?, frac_bits + 2);
                    i32::try_from(value << (14 - frac_bits)).unwrap_or(0)
                } else {
                    0
                };
            }
            matrix.noise_shift = if restart.dither {
                0
            } else {
                r.read_bits(4)? as u32
            };
        }
        self.matrix_count = count;
        Ok(())
    }

    /// Reads one channel's parameters, and the state its IIR filter may give.
    fn read_channel(
        &mut self,
        r: &mut BitReader<'_>,
        ch: usize,
        state: &mut Option<[i32; MAX_ORDER]>,
    ) -> Result<(), Error> {
        let presence = self.presence;
        let channel = self
            .channels
            .get_mut(ch)
            .ok_or(invalid("a TrueHD channel"))?;
        if presence & presence::FIR != 0 && r.read_bit()? {
            let (fir, given) = read_filter(r)?;
            if given.is_some() {
                return Err(invalid("a TrueHD FIR filter with a state"));
            }
            channel.fir = fir;
        }
        if presence & presence::IIR != 0 && r.read_bit()? {
            let (iir, given) = read_filter(r)?;
            channel.iir = iir;
            if given.is_some() {
                *state = given;
            }
        }
        if presence & presence::OFFSET != 0 && r.read_bit()? {
            channel.offset = i32::try_from(sign(r.read_bits(15)?, 15)).unwrap_or(0);
        }
        channel.codebook = r.read_bits(2)? as u8;
        channel.lsbs = r.read_bits(5)? as u32;
        let (fir, iir) = (&channel.fir, &channel.iir);
        if channel.lsbs > MAX_LSBS
            || fir.order + iir.order > MAX_ORDER
            || (fir.order > 0 && iir.order > 0 && fir.shift != iir.shift)
        {
            return Err(invalid("TrueHD channel parameters out of range"));
        }
        Ok(())
    }
}

/// Reads a filter's parameters, and the state it may give: the residuals before the block's
/// first sample, most recent first (observed: only IIR filters may give one).
fn read_filter(r: &mut BitReader<'_>) -> Result<(Filter, Option<[i32; MAX_ORDER]>), Error> {
    let order = r.read_bits(4)? as usize;
    let mut filter = Filter {
        order,
        ..Filter::default()
    };
    if order == 0 {
        return Ok((filter, None));
    }
    if order > MAX_ORDER {
        return Err(invalid("a TrueHD filter of too high an order"));
    }
    filter.shift = r.read_bits(4)? as u32;
    let bits = r.read_bits(5)? as u32;
    let shift = r.read_bits(3)? as u32;
    if bits == 0 || bits + shift > 16 {
        return Err(invalid("TrueHD filter coefficients out of range"));
    }
    for coeff in filter.coeffs.iter_mut().take(order) {
        *coeff = i32::try_from(sign(r.read_bits(bits)?, bits) << shift).unwrap_or(0);
    }
    if !r.read_bit()? {
        return Ok((filter, None));
    }
    let bits = r.read_bits(4)? as u32;
    let shift = r.read_bits(4)? as u32;
    let mut state = [0; MAX_ORDER];
    for value in state.iter_mut().take(order) {
        *value = i32::try_from(sign(r.read_bits(bits)?, bits) << shift)
            .map_err(|_| invalid("a TrueHD filter state out of range"))?;
    }
    Ok((filter, Some(state)))
}

/// `value`, `bits` wide, as a two's complement number.
pub(crate) fn sign(value: u64, bits: u32) -> i64 {
    if bits == 0 {
        return 0;
    }
    let shift = 64 - bits;
    ((value << shift) as i64) >> shift
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
