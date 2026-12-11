//! A block's header and its coded samples. Dolby's description (2018, section 3.3, `block()`)
//! gives the two flags before a block header and the restart header between them; the block
//! header's fields and the coding of the samples were observed with ffmpeg as a black box
//! (`docs/observations/truehd-decoding.md`, "Block layout" and "A channel's samples").

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::bits::Bits;
use crate::huffman;
use crate::matrix::{self, MAX_FRAME};
use crate::params::{self, Channel, History, MAX_TAPS, Params, signed};
use crate::restart::{MAX_CHANNELS, Restart};

/// The fewest samples a block holds (Dolby's description, section 2.4).
const MIN_BLOCK: usize = 8;

/// A substream's samples as they are decoded: each channel's, by its number.
pub(crate) type Samples = [[i32; MAX_FRAME]; MAX_CHANNELS];

/// Reads a block header, after the flags that announce it and any restart header, into
/// `params` and, for an IIR state, `history`. Blocks may hold up to `frame` samples.
pub(crate) fn read_header(
    r: &mut BitReader<'_>,
    restart: &Restart,
    params: &mut Params,
    history: &mut [History; MAX_CHANNELS],
    frame: usize,
) -> Result<(), Error> {
    if params.presence & params::NEW_PRESENCE != 0 && r.read_bit()? {
        params.presence = r.read_bits(8)? as u8;
    }
    let presence = params.presence;
    if presence & params::BLOCK_SIZE != 0 && r.read_bit()? {
        let size = r.read_bits(9)? as usize;
        if !(MIN_BLOCK..=frame).contains(&size) {
            return Err(invalid("a TrueHD block size out of range"));
        }
        params.block_size = size;
    }
    if presence & params::MATRICES != 0 && r.read_bit()? {
        params.matrices = matrix::read(r, restart)?;
    }
    if presence & params::OUTPUT_SHIFTS != 0 && r.read_bit()? {
        let shifts = params.output_shifts.iter_mut();
        for shift in shifts.take(restart.max_matrix_channel + 1) {
            *shift = u32::try_from(signed(r.read_bits(4)?, 4)).map_err(|_| Error::Unsupported {
                at: 0,
                what: "a negative TrueHD output shift, never observed",
            })?;
        }
    }
    if presence & params::QUANT_STEPS != 0 && r.read_bit()? {
        for q in params.quant.iter_mut().take(restart.max_channel + 1) {
            *q = r.read_bits(4)? as u32;
        }
    }
    let coded = restart.min_channel..=restart.max_channel;
    let channels = params.channels.iter_mut().zip(history);
    for (channel, history) in channels.take(*coded.end() + 1).skip(*coded.start()) {
        if r.read_bit()? {
            params::read_channel(r, presence, channel, history)?;
        }
    }
    for ch in coded {
        let (Some(channel), Some(&q)) = (params.channels.get(ch), params.quant.get(ch)) else {
            continue;
        };
        if channel.book != 0 && q > channel.lsbs {
            return Err(invalid(
                "a TrueHD channel with a codebook whose quantisation step is above its LSBs",
            ));
        }
    }
    Ok(())
}

/// How one channel's samples are coded in a block.
#[derive(Debug, Clone, Copy)]
struct Coding {
    /// The Huffman codebook, or 0.
    book: u8,
    /// The bits after the code.
    bits: u32,
    /// Taken from each residual: half the range of those bits, for no codebook and book 3.
    centre: i64,
    /// Added to each residual.
    offset: i64,
    /// The quantisation step, as a power of two.
    quant: u32,
}

impl Coding {
    fn new(channel: &Channel, quant: u32) -> Self {
        let bits = channel.lsbs.saturating_sub(quant);
        let centre = if bits > 0 && matches!(channel.book, 0 | 3) {
            1i64 << (bits - 1)
        } else {
            0
        };
        Self {
            book: channel.book,
            bits,
            centre,
            offset: i64::from(channel.offset),
            quant,
        }
    }

    /// The next residual: `((v · 2^bits + b) − centre + offset) · 2^quant`, with `v` the
    /// Huffman code's value (0 without a codebook) and `b` the bits after it.
    #[inline(always)]
    fn residual(&self, bits: &mut Bits<'_>) -> Result<i64, Error> {
        let window = bits.window();
        let (value, len) = if self.book == 0 {
            (0, 0)
        } else {
            huffman::decode(self.book, window)
                .ok_or(invalid("a TrueHD Huffman code that isn't one"))?
        };
        let low = if self.bits == 0 {
            0
        } else {
            ((window << len) >> (64 - self.bits)) as i64
        };
        bits.consume(len + self.bits)?;
        let coded = (i64::from(value) << self.bits) + low - self.centre + self.offset;
        Ok(coded << self.quant)
    }
}

/// Where a block's samples go and what they need besides the parameters.
pub(crate) struct Data<'a> {
    /// The samples of the access unit so far, by channel.
    pub(crate) samples: &'a mut Samples,
    /// For each sample of the access unit, its bypassed bits, one per matrix in order.
    pub(crate) bypass: &'a mut [u16; MAX_FRAME],
    /// Each channel's filter history.
    pub(crate) history: &'a mut [History; MAX_CHANNELS],
}

/// Reads a block's coded samples from bit `pos` of `segment`, for samples `from` on of the
/// access unit, and says where they end.
pub(crate) fn read_data(
    segment: &[u8],
    pos: u64,
    restart: &Restart,
    params: &Params,
    from: usize,
    data: &mut Data<'_>,
) -> Result<u64, Error> {
    let mut bits = Bits::new(segment, pos);
    let coded = restart.min_channel..=restart.max_channel;
    let mut coding = [None; MAX_CHANNELS];
    for ch in coded.clone() {
        if let (Some(c), Some(channel), Some(&q)) = (
            coding.get_mut(ch),
            params.channels.get(ch),
            params.quant.get(ch),
        ) {
            *c = Some(Coding::new(channel, q));
        }
    }
    for i in from..from + params.block_size {
        let mut mask = 0u16;
        for (k, m) in params.matrices.used().iter().enumerate() {
            if m.bypass {
                mask |= (bits.bit()? as u16) << k;
            }
        }
        if let Some(b) = data.bypass.get_mut(i) {
            *b = mask;
        }
        for ch in coded.clone() {
            let (Some(Some(coding)), Some(channel), Some(history)) = (
                coding.get(ch),
                params.channels.get(ch),
                data.history.get_mut(ch),
            ) else {
                continue;
            };
            let residual = coding.residual(&mut bits)?;
            let sample = predict(channel, coding.quant, residual, history)?;
            if let Some(s) = data.samples.get_mut(ch).and_then(|c| c.get_mut(i)) {
                *s = sample;
            }
        }
    }
    Ok(bits.position())
}

/// A sample from its residual: the residual plus the filters' prediction, the sum of their
/// coefficients times the past samples and past IIR inputs shifted down by the filters' shift
/// and rounded down to a multiple of `2^quant`. The history moves on: the sample, and as the
/// next IIR input the sample less the prediction before that rounding. A sample outside 24
/// bits is refused: ffmpeg keeps its low 24 bits, which no stream was seen to need.
#[inline(always)]
fn predict(
    channel: &Channel,
    quant: u32,
    residual: i64,
    history: &mut History,
) -> Result<i32, Error> {
    let (fir, iir) = (&channel.fir, &channel.iir);
    let mut sum = 0i64;
    for (c, s) in fir.coefs.iter().zip(&history.samples).take(fir.order) {
        sum += i64::from(*c) * i64::from(*s);
    }
    for (c, s) in iir.coefs.iter().zip(&history.inputs).take(iir.order) {
        sum += i64::from(*c) * i64::from(*s);
    }
    let shift = if fir.order > 0 { fir.shift } else { iir.shift };
    let prediction = sum >> shift;
    let sample = residual + (prediction >> quant << quant);
    let input = i32::try_from(sample - prediction);
    let sample = i32::try_from(sample)
        .ok()
        .filter(|s| (-(1 << 23)..1 << 23).contains(s));
    let (Some(sample), Ok(input)) = (sample, input) else {
        return Err(Error::Unsupported {
            at: 0,
            what: "a TrueHD sample outside 24 bits, never observed",
        });
    };
    history.samples.copy_within(..MAX_TAPS - 1, 1);
    history.inputs.copy_within(..MAX_TAPS - 1, 1);
    if let (Some(s), Some(x)) = (history.samples.first_mut(), history.inputs.first_mut()) {
        *s = sample;
        *x = input;
    }
    Ok(sample)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
