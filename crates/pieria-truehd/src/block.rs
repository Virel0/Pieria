//! A block's coded samples, decoded to each channel's samples before the matrices: a Huffman
//! code (or none) and the bits below it give a residual, and the channel's prediction filters
//! add a prediction from its past samples and residuals (US 6,664,913 describes such filters).
//! How the residual is put together and how the prediction is rounded were observed
//! (`docs/observations/truehd-decoding.md`).

use pieria_core::Error;

use crate::bits::Bits;
use crate::huffman::{LOOKUP, MAX_CODE};
use crate::params::{Channel, MAX_ORDER, Params};
use crate::restart::{MAX_CHANNELS, Restart};

/// The most samples an access unit holds per channel, at 176.4 and 192 kHz.
pub(crate) const MAX_FRAME: usize = 160;
/// The past samples and residuals kept for the filters.
pub(crate) const HISTORY: usize = MAX_ORDER;

/// One channel's samples before the matrices, and what its IIR filter takes (each sample less
/// its prediction before rounding): the last [`HISTORY`] of the access unit before, then this
/// one's.
#[derive(Debug, Clone)]
pub(crate) struct Lane {
    pub(crate) samples: [i32; HISTORY + MAX_FRAME],
    pub(crate) residuals: [i32; HISTORY + MAX_FRAME],
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            samples: [0; HISTORY + MAX_FRAME],
            residuals: [0; HISTORY + MAX_FRAME],
        }
    }
}

impl Lane {
    /// Keeps the last [`HISTORY`] samples and residuals of an access unit of `len` samples for
    /// the next.
    pub(crate) fn carry(&mut self, len: usize) {
        self.samples.copy_within(len..len + HISTORY, 0);
        self.residuals.copy_within(len..len + HISTORY, 0);
    }

    /// Puts an IIR filter's state, most recent first, in place of the residuals before the
    /// next sample, `at` samples into the access unit.
    pub(crate) fn set_state(&mut self, at: usize, state: &[i32; MAX_ORDER]) {
        let before = self.residuals.get_mut(at..at + HISTORY).unwrap_or_default();
        for (to, from) in before.iter_mut().rev().zip(state) {
            *to = *from;
        }
    }
}

/// What a block decodes each channel with, worked out once for the block.
#[derive(Debug, Clone, Copy)]
struct Coding {
    /// The codebook's lookup, if it has one.
    book: Option<&'static [(i8, u8); 512]>,
    /// The bits below the code.
    lsbs: u32,
    /// Added to the coded value: the channel's offset, less half the range of the bits below
    /// the code where the codebook centres them (none, and codebook 3).
    bias: i64,
    /// The quantisation step, as a power of two.
    step: u32,
    /// The filter coefficients, last first, so that they line up with the history.
    fir: [i64; MAX_ORDER],
    iir: [i64; MAX_ORDER],
    /// The filters' fractional bits.
    shift: u32,
}

impl Coding {
    fn new(channel: &Channel, step: u32) -> Self {
        let lsbs = channel.lsbs.saturating_sub(step);
        let centred = matches!(channel.codebook, 0 | 3) && lsbs > 0;
        let centre = if centred { 1i64 << (lsbs - 1) } else { 0 };
        let book = match channel.codebook {
            0 => None,
            n => LOOKUP.get(usize::from(n) - 1),
        };
        let reversed = |filter: &crate::params::Filter| {
            let mut out = [0i64; MAX_ORDER];
            for (to, from) in out.iter_mut().rev().zip(filter.coeffs.iter()) {
                *to = i64::from(*from);
            }
            out
        };
        let shift = if channel.fir.order > 0 {
            channel.fir.shift
        } else {
            channel.iir.shift
        };
        Self {
            book,
            lsbs,
            bias: i64::from(channel.offset) - centre,
            step,
            fir: reversed(&channel.fir),
            iir: reversed(&channel.iir),
            shift,
        }
    }
}

/// Decodes a block's samples, `at` samples into the access unit, for the channels the
/// substream codes, into `lanes`; the bits each sample brings for the matrices that bypass go in
/// `bypass`, one bit per matrix.
pub(crate) fn decode(
    bits: &mut Bits<'_>,
    params: &Params,
    restart: &Restart,
    at: usize,
    lanes: &mut [Lane; MAX_CHANNELS],
    bypass: &mut [u16; MAX_FRAME],
) -> Result<(), Error> {
    let first = restart.min_channel;
    let count = restart.max_channel + 1 - first;
    let mut coding = [None; MAX_CHANNELS];
    for (ch, slot) in coding.iter_mut().enumerate().skip(first).take(count) {
        let channel = params.channels.get(ch).ok_or(invalid())?;
        let step = params.quant_step.get(ch).copied().unwrap_or(0);
        *slot = Some(Coding::new(channel, step));
    }
    let bypassing: u16 = params
        .matrices()
        .iter()
        .enumerate()
        .filter(|(_, m)| m.bypass)
        .fold(0, |mask, (i, _)| mask | (1 << i));
    let end = at + params.block_size;
    let slots = bypass.get_mut(at..end).ok_or(invalid())?;
    for (offset, bypassed) in slots.iter_mut().enumerate() {
        *bypassed = 0;
        let mut rest = bypassing;
        while rest != 0 {
            let m = rest.trailing_zeros();
            *bypassed |= u16::try_from(bits.bit()? << m).unwrap_or(0);
            rest &= rest - 1;
        }
        let k = HISTORY + at + offset;
        for (lane, coding) in lanes.iter_mut().zip(&coding).skip(first).take(count) {
            let Some(coding) = coding else { continue };
            sample(bits, coding, lane, k)?;
        }
    }
    Ok(())
}

/// Decodes one sample of one channel, at `k` in its lane.
#[inline(always)]
fn sample(bits: &mut Bits<'_>, coding: &Coding, lane: &mut Lane, k: usize) -> Result<(), Error> {
    let window = bits.window();
    let (value, used) = match coding.book {
        Some(book) => {
            let index = (window >> (64 - MAX_CODE)) as usize;
            let (value, len) = book.get(index).copied().unwrap_or((0, 0));
            if len == 0 {
                return Err(Error::Invalid {
                    at: 0,
                    what: "a TrueHD Huffman code that isn't in its codebook",
                });
            }
            (i64::from(value), u32::from(len))
        }
        None => (0, 0),
    };
    let lsbs = coding.lsbs;
    let low = if lsbs == 0 {
        0
    } else {
        ((window << used) >> (64 - lsbs)) as i64
    };
    bits.consume(used + lsbs)?;
    let residual = (((value << lsbs) | low) + coding.bias) << coding.step;
    let past = lane.samples.get(k - HISTORY..k).ok_or(invalid())?;
    let errors = lane.residuals.get(k - HISTORY..k).ok_or(invalid())?;
    let mut acc = 0i64;
    for ((c, s), (d, e)) in coding
        .fir
        .iter()
        .zip(past)
        .zip(coding.iir.iter().zip(errors))
    {
        acc += c * i64::from(*s) + d * i64::from(*e);
    }
    // The prediction is rounded down to the quantisation step; the IIR filter's next input is
    // the sample less the prediction before that rounding (observed).
    let unrounded = acc >> coding.shift;
    let sample = residual + (unrounded & !((1i64 << coding.step) - 1));
    let (Ok(out), Ok(error)) = (i32::try_from(sample), i32::try_from(sample - unrounded)) else {
        return Err(Error::Invalid {
            at: 0,
            what: "a TrueHD sample out of range",
        });
    };
    if let (Some(s), Some(e)) = (lane.samples.get_mut(k), lane.residuals.get_mut(k)) {
        *s = out;
        *e = error;
    }
    Ok(())
}

fn invalid() -> Error {
    Error::Invalid {
        at: 0,
        what: "a TrueHD block past its access unit",
    }
}
