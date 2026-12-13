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
            *shift = u32::try_from(signed(r.read_bits(4)?, 4))
                .map_err(|_| invalid("a negative TrueHD output shift, never observed"))?;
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
#[derive(Debug, Clone, Copy, Default)]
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

/// A channel's filters, ready for [`predict`].
#[derive(Debug, Clone, Copy, Default)]
struct Filters {
    /// The FIR filter's coefficients, for the most recent past sample first.
    fir: [i32; MAX_TAPS],
    /// The IIR filter's coefficients, for the most recent past input first.
    iir: [i32; MAX_TAPS],
    /// How many coefficients the FIR filter has.
    fir_order: usize,
    /// How many coefficients the IIR filter has.
    iir_order: usize,
    /// How far the prediction is shifted down.
    shift: u32,
}

impl Filters {
    fn new(channel: &Channel) -> Self {
        let (fir, iir) = (&channel.fir, &channel.iir);
        Self {
            fir: fir.coefs,
            iir: iir.coefs,
            fir_order: fir.order,
            iir_order: iir.order,
            shift: if fir.order > 0 { fir.shift } else { iir.shift },
        }
    }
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
    let (first, last) = (restart.min_channel, restart.max_channel);
    let count = (last + 1).saturating_sub(first);
    let mut coding = [(Coding::default(), Filters::default()); MAX_CHANNELS];
    let channels = params.channels.iter().zip(&params.quant).skip(first);
    for (c, (channel, &q)) in coding.iter_mut().zip(channels).take(count) {
        *c = (Coding::new(channel, q), Filters::new(channel));
    }
    let coding = coding.get(..count).unwrap_or_default();
    let history = data.history.get_mut(first..).unwrap_or_default();
    let size = params.block_size;
    let bypassed = params.matrices.used().iter().any(|m| m.bypass);
    if !bypassed {
        let block = data.bypass.get_mut(from..from + size).unwrap_or_default();
        block.fill(0);
    }
    for i in from..from + size {
        if bypassed {
            let mut mask = 0u16;
            for (k, m) in params.matrices.used().iter().enumerate() {
                if m.bypass {
                    mask |= (bits.bit()? as u16) << k;
                }
            }
            if let Some(b) = data.bypass.get_mut(i) {
                *b = mask;
            }
        }
        let rows = data.samples.iter_mut().skip(first);
        for (((coding, filters), history), row) in coding.iter().zip(history.iter_mut()).zip(rows) {
            let residual = coding.residual(&mut bits)?;
            let sample = predict(filters, coding.quant, residual, history)?;
            if let Some(s) = row.get_mut(i) {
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
    filters: &Filters,
    quant: u32,
    residual: i64,
    history: &mut History,
) -> Result<i32, Error> {
    let fir = filters.fir.iter().zip(&history.samples);
    let iir = filters.iir.iter().zip(&history.inputs);
    let mut sum = 0i64;
    for (c, s) in fir.take(filters.fir_order) {
        sum += i64::from(*c) * i64::from(*s);
    }
    for (c, s) in iir.take(filters.iir_order) {
        sum += i64::from(*c) * i64::from(*s);
    }
    let prediction = sum >> filters.shift;
    let sample = residual + (prediction >> quant << quant);
    let input = i32::try_from(sample - prediction);
    let sample = i32::try_from(sample)
        .ok()
        .filter(|s| (-(1 << 23)..1 << 23).contains(s));
    let (Some(sample), Ok(input)) = (sample, input) else {
        return Err(invalid("a TrueHD sample outside 24 bits"));
    };
    // Whole arrays are written, so the next sample's loads of them come straight from these
    // stores.
    let [a, b, c, d, e, f, g, _] = history.samples;
    history.samples = [sample, a, b, c, d, e, f, g];
    let [a, b, c, d, e, f, g, _] = history.inputs;
    history.inputs = [input, a, b, c, d, e, f, g];
    Ok(sample)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
