//! Decoding a frame (`docs/observations/alac-frames.md`): elements of one or two channels, each
//! either its samples whole ("escaped") or its residuals entropy-coded and predicted, a pair's
//! two channels mixed, and low bits kept apart from the predicted high ones, until an end tag.

pub use pieria_core::audio::Block;
use pieria_core::{Error, Limits};

use crate::bits::Bits;
use crate::config::Config;
use crate::predict::{Predictor, extend, unpredict};
use crate::rice::{Coder, residuals};

/// The element tags: a single channel, a pair, a low-frequency channel, and the end.
const SINGLE: u32 = 0;
const PAIR: u32 = 1;
const LOW_FREQUENCY: u32 = 3;
const END: u32 = 7;

/// The largest mix shift both decoders take.
const MAX_MIX_SHIFT: u32 = 31;

/// Decodes ALAC frames one at a time, reusing its buffers from frame to frame. A Matroska block
/// or an MP4 sample holds exactly one frame.
///
/// Each frame decodes to a [`Block`] of the setup's channels and bit depth, in the order the
/// frame codes them: for its channel count, the order Apple's cookie description gives (C; L R;
/// C L R; C L R Cs; C L R Ls Rs; C L R Ls Rs LFE; C L R Ls Rs Cs LFE; C Lc Rc L R Ls Rs LFE).
#[derive(Debug, Clone)]
pub struct Decoder {
    config: Config,
    limits: Limits,
    /// The decoded frame, planar.
    samples: Vec<i32>,
    /// An element's low bits, a channel's after the other's.
    low: Vec<i32>,
}

/// One element's header fields after its tag.
#[derive(Debug, Clone, Copy)]
struct Element {
    /// Channels: 1 or 2.
    width: usize,
    /// Bytes of each sample kept apart from prediction: 0 to 2.
    shift: u32,
    /// Whether the samples are stored whole.
    escaped: bool,
}

impl Decoder {
    /// A decoder for the stream `config` describes, within `limits`.
    pub fn new(config: Config, limits: Limits) -> Self {
        Self {
            config,
            limits,
            samples: Vec::new(),
            low: Vec::new(),
        }
    }

    /// The stream's setup.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Decodes the frame `data` holds. Bytes after its end tag are ignored. A frame that breaks
    /// the format, or that one of the two decoders observed refuses, is [`Error::Invalid`].
    pub fn decode(&mut self, data: &[u8]) -> Result<Block<'_>, Error> {
        let channels = usize::from(self.config.channels);
        let mut bits = Bits::new(data);
        let mut filled = 0;
        let mut len = None;
        loop {
            if bits.overran() {
                return Err(Error::Truncated {
                    at: data.len() as u64,
                });
            }
            let width = match bits.read(3) {
                END => break,
                SINGLE | LOW_FREQUENCY => 1,
                PAIR => 2,
                _ => return Err(invalid("an ALAC element that isn't a channel or a pair")),
            };
            if filled + width > channels {
                return Err(invalid("an ALAC frame with more channels than its setup"));
            }
            // The element's instance and 12 bits both decoders ignore.
            bits.skip(16);
            let sized = bits.read(1) == 1;
            let shift = bits.read(2);
            let escaped = bits.read(1) == 1;
            let n = if sized {
                bits.read(32)
            } else {
                self.config.frame_length
            };
            if n == 0 || n > self.config.frame_length {
                return Err(invalid("an ALAC frame longer than its setup's, or empty"));
            }
            let n = n as usize;
            match len {
                None => {
                    self.reserve(channels, n)?;
                    len = Some(n);
                }
                Some(l) if l != n => {
                    return Err(invalid("an ALAC frame whose elements differ in length"));
                }
                Some(_) => {}
            }
            let element = Element {
                width,
                shift,
                escaped,
            };
            self.element(&mut bits, element, filled, n)?;
            filled += width;
        }
        if bits.overran() {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        }
        let n = len.unwrap_or(0);
        if filled != channels {
            return Err(invalid("an ALAC frame with fewer channels than its setup"));
        }
        Ok(Block {
            sample_rate: self.config.sample_rate,
            bits_per_sample: self.config.bit_depth,
            channels: self.config.channels,
            len: n,
            samples: self.samples.get(..channels * n).unwrap_or_default(),
        })
    }

    /// Swaps the buffer the last frame decoded into with `other`, so a frame can be kept while
    /// the decoder goes on into another buffer.
    pub(crate) fn swap_samples(&mut self, other: &mut Vec<i32>) {
        std::mem::swap(&mut self.samples, other);
    }

    /// Makes room for `channels` channels of `n` samples, within the limits.
    fn reserve(&mut self, channels: usize, n: usize) -> Result<(), Error> {
        let bytes = (channels as u64 + 2) * n as u64 * 4;
        self.limits.allocation(bytes, 0)?;
        self.samples.resize(channels * n, 0);
        self.low.resize(2 * n, 0);
        Ok(())
    }

    /// Decodes one element of `n` samples into channels `first` on.
    fn element(
        &mut self,
        bits: &mut Bits<'_>,
        element: Element,
        first: usize,
        n: usize,
    ) -> Result<(), Error> {
        let depth = u32::from(self.config.bit_depth);
        let width = element.width;
        let out = self
            .samples
            .get_mut(first * n..(first + width) * n)
            .ok_or(invalid("an ALAC element past its frame's channels"))?;
        if element.escaped {
            // With low bytes set, ffmpeg's and Apple's decoders read a single channel's
            // samples differently, and ffmpeg's refuses a 32-bit pair without them.
            if (width == 1 && element.shift != 0)
                || (width == 2 && depth == 32 && element.shift == 0)
            {
                return Err(invalid(
                    "an escaped ALAC channel with low bytes, or a 32-bit pair without",
                ));
            }
            interleaved(bits, out, n, |bits| bits.signed(depth));
            return Ok(());
        }
        let mix_shift = bits.read(8);
        let mix = bits.read(8) as u8 as i8;
        if element.shift > 2 {
            return Err(invalid("ALAC low bits of three bytes"));
        }
        let low_bits = 8 * element.shift;
        // A pair's channels each take a bit more, for the mixing.
        let bits_of = depth - low_bits + width as u32 - 1;
        if bits_of > 32 {
            return Err(invalid("a 32-bit ALAC pair without low bits"));
        }
        let mix_used = width == 2 && mix != 0;
        // ffmpeg's decoder refuses larger shifts and undoes negative mixes otherwise than
        // Apple's; no encoder writes either.
        if mix_used && (mix_shift > MAX_MIX_SHIFT || mix < 0) {
            return Err(invalid("an ALAC mix shift over 31, or a negative mix"));
        }
        let mut headers = [(Predictor::default(), 0u32); 2];
        for (predictor, factor) in headers.iter_mut().take(width) {
            *factor = read_predictor(bits, predictor)?;
        }
        let low = self.low.get_mut(..width * n).unwrap_or_default();
        if low_bits > 0 {
            interleaved(bits, low, n, |bits| bits.read(low_bits) as i32);
        }
        let config = &self.config;
        for (channel, (predictor, factor)) in out.chunks_exact_mut(n).zip(headers.iter_mut()) {
            let coder = Coder {
                pb: u32::from(config.pb) * *factor / 4,
                mb: u32::from(config.mb),
                kb: u32::from(config.kb),
            };
            residuals(bits, channel, bits_of, coder)?;
            unpredict(channel, predictor, bits_of);
        }
        if mix_used {
            let (u, v) = out.split_at_mut(n);
            unmix(u, v, mix_shift, i32::from(mix));
        }
        // A pair's channels, and anything with low bits, can pass the bit depth: both decoders
        // wrap them to it.
        if low_bits > 0 {
            for (s, l) in out.iter_mut().zip(low.iter()) {
                *s = extend(s.wrapping_shl(low_bits) | l, depth);
            }
        } else if width == 2 {
            for s in out.iter_mut() {
                *s = extend(*s, depth);
            }
        }
        Ok(())
    }
}

/// Fills `out`, channels of `n` samples one after another, with values read a sample of every
/// channel at a time, as escaped samples and low bits are written.
fn interleaved(
    bits: &mut Bits<'_>,
    out: &mut [i32],
    n: usize,
    mut read: impl FnMut(&mut Bits<'_>) -> i32,
) {
    let width = out.len() / n.max(1);
    for i in 0..n {
        for c in 0..width {
            if let Some(s) = out.get_mut(c * n + i) {
                *s = read(bits);
            }
        }
    }
}

/// Reads a channel's predictor header into `predictor` and gives its factor for the entropy
/// coder's `pb`, in quarters. Taken only as both decoders decode it alike: mode 0 (Apple's
/// decoder refuses others, ffmpeg's ignores them), a shift above 0 and a factor above 0 (which
/// ffmpeg's refuses).
fn read_predictor(bits: &mut Bits<'_>, predictor: &mut Predictor) -> Result<u32, Error> {
    let mode = bits.read(4);
    predictor.shift = bits.read(4);
    let factor = bits.read(3);
    let order = bits.read(5) as usize;
    if mode != 0 {
        return Err(invalid("an ALAC prediction mode other than 0"));
    }
    if predictor.shift == 0 || factor == 0 {
        return Err(invalid("an ALAC predictor shift or history factor of 0"));
    }
    predictor.order = order;
    // Written newest sample's first; kept oldest's first.
    for i in (0..order).rev() {
        if let Some(c) = predictor.coefficients.get_mut(i) {
            *c = bits.signed(16);
        }
    }
    Ok(factor)
}

/// Undoes a pair's mixing: `u` becomes the left channel and `v` the right.
fn unmix(u: &mut [i32], v: &mut [i32], shift: u32, mix: i32) {
    for (a, b) in u.iter_mut().zip(v.iter_mut()) {
        let right = a.wrapping_sub(b.wrapping_mul(mix) >> shift);
        *a = right.wrapping_add(*b);
        *b = right;
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
