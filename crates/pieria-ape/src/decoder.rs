// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! Decoding a frame: its checksum, the codes that say which channels are silent or the same, and
//! its channels' numbers in turn, each sample put together with the filters and predictor of its
//! channel. Nothing is kept from one frame to the next.

use pieria_bits::crc32_ieee_after;
use pieria_core::Error;

use crate::header::Info;
use crate::number::{Mixed, Narrow, Wide};
use crate::pcm::{pack, unpair};
use crate::predictor::{Current, Early, Predictor};
use crate::range::{Code, Coder, DAMAGED, New, Old};

/// Samples per channel decoded at a time, before they're packed and checked.
const BATCH: usize = 1024;

/// Codes a frame may start with. In frames of one channel, silence is the first of them.
mod code {
    pub(super) const LEFT_SILENT: u32 = 1;
    pub(super) const RIGHT_SILENT: u32 = 2;
    pub(super) const SAME: u32 = 4;
}

/// The predictors of a file's channels, by the widths its version and sample size take.
#[derive(Debug)]
enum Channels {
    Early(Vec<Early>),
    Narrow(Vec<Current<Narrow>>),
    /// 24-bit audio, which either width may have been used for: which was, the file doesn't
    /// say, so a frame that fails with one is tried with the other.
    Either {
        narrow: Vec<Current<Narrow>>,
        mixed: Vec<Current<Mixed>>,
        /// Which the last good frame took.
        is_mixed: bool,
    },
    Wide(Vec<Current<Wide>>),
}

/// Decodes a file's frames, each on its own.
#[derive(Debug)]
pub(crate) struct Decoder {
    info: Info,
    channels: Channels,
    batch: Vec<i32>,
}

impl Decoder {
    /// A decoder for frames of the file `info` describes.
    pub(crate) fn new(info: &Info) -> Self {
        fn predictors<P: Predictor>(info: &Info) -> Vec<P> {
            (0..info.channels)
                .map(|_| P::new(info.level, info.version))
                .collect()
        }
        Self {
            info: *info,
            channels: match (info.version, info.bits_per_sample) {
                (..3950, _) => Channels::Early(predictors(info)),
                (_, 32) => Channels::Wide(predictors(info)),
                (3990.., 24) => Channels::Either {
                    narrow: predictors(info),
                    mixed: predictors(info),
                    is_mixed: false,
                },
                _ => Channels::Narrow(predictors(info)),
            },
            batch: Vec::new(),
        }
    }

    /// Decodes the frame in `data`, `samples` for each channel, into `out`, as a WAV file holds
    /// them, and checks them against the frame's checksum.
    pub(crate) fn frame(
        &mut self,
        data: &[u8],
        samples: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let Self {
            info,
            channels,
            batch,
        } = self;
        let frame = Frame::new(data, samples, info)?;
        match channels {
            Channels::Early(p) => frame.decode::<Old, _>(p, batch, out),
            Channels::Wide(p) => frame.decode_any(p, batch, out),
            Channels::Narrow(p) => frame.decode_any(p, batch, out),
            Channels::Either {
                narrow,
                mixed,
                is_mixed,
            } => {
                for _ in 0..2 {
                    let decoded = if *is_mixed {
                        frame.decode_any(mixed, batch, out)
                    } else {
                        frame.decode_any(narrow, batch, out)
                    };
                    if decoded.is_ok() {
                        return Ok(());
                    }
                    *is_mixed = !*is_mixed;
                }
                Err(DAMAGED)
            }
        }
    }
}

/// A frame's data, past its checksum and codes.
#[derive(Debug, Clone, Copy)]
struct Frame<'a> {
    info: &'a Info,
    data: &'a [u8],
    samples: usize,
    /// The checksum, without its lowest bit.
    checksum: u32,
    codes: u32,
}

impl<'a> Frame<'a> {
    fn new(data: &'a [u8], samples: usize, info: &'a Info) -> Result<Self, Error> {
        let (checksum, mut data) = data.split_first_chunk().ok_or(DAMAGED)?;
        let checksum = u32::from_be_bytes(*checksum);
        let mut codes = 0;
        if checksum >> 31 == 1 {
            let (bytes, rest) = data.split_first_chunk().ok_or(DAMAGED)?;
            codes = u32::from_be_bytes(*bytes);
            data = rest;
        }
        Ok(Self {
            info,
            data,
            samples,
            checksum: checksum & 0x7FFF_FFFF,
            codes,
        })
    }

    /// Decodes with the way of coding numbers the file's version has.
    fn decode_any<P: Predictor>(
        &self,
        predictors: &mut [P],
        batch: &mut Vec<i32>,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        if self.info.version < 3990 {
            self.decode::<Old, P>(predictors, batch, out)
        } else {
            self.decode::<New, P>(predictors, batch, out)
        }
    }

    fn decode<C: Code, P: Predictor>(
        &self,
        predictors: &mut [P],
        batch: &mut Vec<i32>,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let info = self.info;
        let channels = usize::from(info.channels);
        out.clear();
        out.reserve_exact(self.samples * info.block_bytes());
        for predictor in predictors.iter_mut() {
            predictor.reset();
        }
        let mut coder = Coder::new(self.data);
        let mut states = [C::START; 32];
        let silent = match channels {
            1 => self.codes & code::LEFT_SILENT != 0,
            2 => self.codes & 3 == code::LEFT_SILENT | code::RIGHT_SILENT,
            _ => false,
        };
        let mut before = 0;
        let mut crc = 0;
        let mut left = self.samples;
        while left > 0 {
            let len = left.min(BATCH);
            batch.clear();
            batch.resize(len * channels, 0);
            match (&mut *predictors, &mut states) {
                _ if silent => {}
                ([x, y], [of_x, of_y, ..]) if self.codes & code::SAME == 0 => {
                    let (blocks, _) = batch.as_chunks_mut();
                    pair(&mut coder, (x, of_x), (y, of_y), &mut before, blocks)?;
                }
                ([x, _], [of_x, ..]) => {
                    for [sample, _] in batch.as_chunks_mut().0 {
                        *sample = x.sample(of_x.number(&mut coder)?, 0);
                    }
                }
                (all, states) => {
                    for block in batch.chunks_exact_mut(channels) {
                        let channels = all.iter_mut().zip(states.iter_mut());
                        for (sample, (predictor, state)) in block.iter_mut().zip(channels) {
                            *sample = predictor.sample(state.number(&mut coder)?, 0);
                        }
                    }
                }
            }
            if coder.overrun() {
                return Err(DAMAGED);
            }
            unpair(batch, info);
            let start = out.len();
            pack(batch, info.bits_per_sample, out);
            crc = crc32_ieee_after(crc, out.get(start..).unwrap_or_default());
            left -= len;
        }
        if crc >> 1 == self.checksum {
            Ok(())
        } else {
            Err(DAMAGED)
        }
    }
}

/// Decodes `blocks`, the samples of a pair: `x` and `y`, each with its numbers' state, where
/// `before` is `x`'s last sample.
#[inline(always)]
fn pair<C: Code, P: Predictor>(
    coder: &mut Coder<'_>,
    (x, of_x): (&mut P, &mut C),
    (y, of_y): (&mut P, &mut C),
    before: &mut i32,
    blocks: &mut [[i32; 2]],
) -> Result<(), Error> {
    for block in blocks {
        *block = if P::CROSS {
            let number_y = of_y.number(coder)?;
            let number_x = of_x.number(coder)?;
            let sample_y = y.sample(number_y, *before);
            *before = x.sample(number_x, sample_y);
            [*before, sample_y]
        } else {
            [
                x.sample(of_x.number(coder)?, 0),
                y.sample(of_y.number(coder)?, 0),
            ]
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests;
