//! The decoding parameters a substream's block headers set, what they are after a restart
//! header, and the prediction filters with the history they run on. Dolby's description gives
//! none of this; it was observed with ffmpeg as a black box, on crafted streams and on whole
//! streams (`docs/observations/truehd-decoding.md`, "Block layout" and "A channel's samples").
//! US 6,664,913 describes the filters: an FIR filter on past samples and an IIR filter on past
//! residuals.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::matrix::Matrices;
use crate::restart::MAX_CHANNELS;

/// The most taps the two filters of a channel have together.
pub(crate) const MAX_TAPS: usize = 8;
/// The highest IIR filter order.
const MAX_IIR: usize = 4;
/// The most bits a coefficient and its shift take together.
const MAX_COEF_BITS: u32 = 16;
/// The most LSBs a channel's samples may have: Pieria refuses more, as 24-bit samples never
/// need them and no stream was seen with them.
const MAX_LSBS: u32 = 24;

/// Presence bit: the block header may give new presence bits.
pub(crate) const NEW_PRESENCE: u8 = 0x01;
/// Presence bit: the block header may give a block size.
pub(crate) const BLOCK_SIZE: u8 = 0x80;
/// Presence bit: the block header may give matrices.
pub(crate) const MATRICES: u8 = 0x40;
/// Presence bit: the block header may give output shifts.
pub(crate) const OUTPUT_SHIFTS: u8 = 0x20;
/// Presence bit: the block header may give quantisation steps.
pub(crate) const QUANT_STEPS: u8 = 0x10;
/// Presence bit: a channel's parameters may give an FIR filter.
pub(crate) const FIR: u8 = 0x08;
/// Presence bit: a channel's parameters may give an IIR filter.
pub(crate) const IIR: u8 = 0x04;
/// Presence bit: a channel's parameters may give an offset.
pub(crate) const OFFSET: u8 = 0x02;

/// A prediction filter: its coefficients, already shifted up by their coefficient shift.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    /// How many coefficients; 0 for no filter.
    pub(crate) order: usize,
    /// How far the prediction is shifted down.
    pub(crate) shift: u32,
    /// The coefficients, for the most recent past value first.
    pub(crate) coefs: [i32; MAX_TAPS],
}

/// One channel's parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Channel {
    /// The FIR filter, on past samples.
    pub(crate) fir: Filter,
    /// The IIR filter, on past IIR inputs.
    pub(crate) iir: Filter,
    /// Added to each residual before its quantisation step.
    pub(crate) offset: i32,
    /// The Huffman codebook, 1 to 3, or 0 for none.
    pub(crate) book: u8,
    /// How many bits each sample codes below its Huffman code, with the quantisation step.
    pub(crate) lsbs: u32,
}

impl Default for Channel {
    /// The parameters after a restart header: no filters, no offset, no codebook, 24 LSBs.
    fn default() -> Self {
        Self {
            fir: Filter::default(),
            iir: Filter::default(),
            offset: 0,
            book: 0,
            lsbs: MAX_LSBS,
        }
    }
}

/// A channel's filter history: the past samples and the past IIR inputs, most recent first. A
/// restart header leaves it as it is; only an IIR state replaces the IIR inputs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct History {
    /// Past samples.
    pub(crate) samples: [i32; MAX_TAPS],
    /// Past IIR inputs: each sample less its prediction before the quantisation step.
    pub(crate) inputs: [i32; MAX_TAPS],
}

/// A substream's parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Params {
    /// Which fields block headers may give.
    pub(crate) presence: u8,
    /// Samples per block.
    pub(crate) block_size: usize,
    /// The matrices.
    pub(crate) matrices: Matrices,
    /// How far each matrix channel is shifted up at the end.
    pub(crate) output_shifts: [u32; MAX_CHANNELS],
    /// Each channel's quantisation step, as a power of two.
    pub(crate) quant: [u32; MAX_CHANNELS],
    /// Each channel's parameters.
    pub(crate) channels: [Channel; MAX_CHANNELS],
}

impl Default for Params {
    /// The parameters after a restart header: every field may be given, blocks of 8 samples,
    /// no matrices, shifts or quantisation steps, and each channel's defaults.
    fn default() -> Self {
        Self {
            presence: 0xFF,
            block_size: 8,
            matrices: Matrices::default(),
            output_shifts: [0; MAX_CHANNELS],
            quant: [0; MAX_CHANNELS],
            channels: [Channel::default(); MAX_CHANNELS],
        }
    }
}

/// Reads a channel's parameters, after the flag that announces them, with the fields
/// `presence` allows, into `channel`, and an IIR state into `history`.
pub(crate) fn read_channel(
    r: &mut BitReader<'_>,
    presence: u8,
    channel: &mut Channel,
    history: &mut History,
) -> Result<(), Error> {
    if presence & FIR != 0 && r.read_bit()? {
        channel.fir = read_filter(r, MAX_TAPS, None)?;
    }
    if presence & IIR != 0 && r.read_bit()? {
        channel.iir = read_filter(r, MAX_IIR, Some(&mut history.inputs))?;
    }
    let (fir, iir) = (channel.fir, channel.iir);
    if fir.order + iir.order > MAX_TAPS {
        return Err(invalid("TrueHD filters of more than 8 taps"));
    }
    if fir.order > 0 && iir.order > 0 && fir.shift != iir.shift {
        return Err(invalid("TrueHD filters with different shifts"));
    }
    if presence & OFFSET != 0 && r.read_bit()? {
        channel.offset = signed(r.read_bits(15)?, 15);
    }
    channel.book = r.read_bits(2)? as u8;
    channel.lsbs = r.read_bits(5)? as u32;
    if channel.lsbs > MAX_LSBS {
        return Err(Error::Unsupported {
            at: 0,
            what: "a TrueHD channel of more than 24 LSBs, never observed",
        });
    }
    Ok(())
}

/// Reads a filter of at most `most` coefficients, and its state into `state` if it may have
/// one (an IIR filter's); an FIR filter with a state is refused, as ffmpeg refuses it.
fn read_filter(
    r: &mut BitReader<'_>,
    most: usize,
    state: Option<&mut [i32; MAX_TAPS]>,
) -> Result<Filter, Error> {
    let order = r.read_bits(4)? as usize;
    if order > most {
        return Err(invalid("a TrueHD filter of too high an order"));
    }
    let mut filter = Filter {
        order,
        ..Filter::default()
    };
    if order == 0 {
        return Ok(filter);
    }
    filter.shift = r.read_bits(4)? as u32;
    let bits = r.read_bits(5)? as u32;
    let coef_shift = r.read_bits(3)? as u32;
    if bits == 0 || bits + coef_shift > MAX_COEF_BITS {
        return Err(invalid("a TrueHD filter coefficient of too many bits"));
    }
    for coef in filter.coefs.iter_mut().take(order) {
        *coef = signed(r.read_bits(bits)?, bits) << coef_shift;
    }
    if r.read_bit()? {
        let Some(state) = state else {
            return Err(invalid("a TrueHD FIR filter with a state"));
        };
        let bits = r.read_bits(4)? as u32;
        let shift = r.read_bits(4)? as u32;
        for value in state.iter_mut().take(order) {
            *value = signed(r.read_bits(bits)?, bits) << shift;
        }
    }
    Ok(filter)
}

/// `value`, `bits` wide, as a two's complement number; 0 for no bits.
pub(crate) fn signed(value: u64, bits: u32) -> i32 {
    if bits == 0 {
        return 0;
    }
    let up = 64 - bits;
    ((value << up) as i64 >> up) as i32
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
