//! Changing decoded audio's sample rate, through the `rubato` crate's synchronous FFT resampler:
//! a [`Resampler`] takes a stream's planar blocks at one rate, as Pieria's decoders hand them
//! out (`pieria_core::audio`'s [`Block`] and [`FloatBlock`]), and hands out [`FloatBlock`]s at
//! another, delay removed, so the output starts where the input did and, once
//! [`finish`](Resampler::finish)ed, lasts as long: ⌈input samples × new rate ÷ old rate⌉ samples
//! per channel, as ffmpeg's `aresample` gives. `docs/decisions/resampling.md` says why.

#![forbid(unsafe_code)]

use pieria_core::audio::{Block, FloatBlock};
use pieria_core::{Error, Limits};
use rubato::audioadapter_buffers::direct::SequentialSlice;
use rubato::{Fft, FixedSync, Resampler as _, WindowFunction};

/// The samples per channel each FFT block holds on its shorter side, input or output, at
/// least: rounded up to an even number of the rates' smallest common block. A shorter block
/// widens the filter's transition band; a longer one costs delay and memory for no measured
/// gain.
const CHUNK: usize = 1024;

/// Float samples must stay below this, 2^16 or 96 dB over full scale: far past anything a float
/// file holds. `rubato` panics on a sample that isn't a number, and sums of samples near
/// `f32::MAX` overflow its FFT into one.
const MAX_FLOAT: f32 = 65_536.0;

/// Resamples one stream, a block at a time.
pub struct Resampler {
    fft: Fft<f32>,
    rate_in: u32,
    rate_out: u32,
    channels: usize,
    chunk_in: usize,
    chunk_out: usize,
    /// Input waiting for a whole chunk, planar: channel `c`'s from `c × chunk_in`.
    pending: Vec<f32>,
    /// Samples per channel in `pending`.
    held: usize,
    /// One chunk's output, planar, `chunk_out` per channel.
    output: Vec<f32>,
    /// Output samples per channel still to drop: the resampler's delay.
    skip: usize,
    /// Input samples per channel taken.
    taken: u64,
    /// Output samples per channel handed out.
    given: u64,
    /// Integer blocks as floats, reused.
    scratch: Vec<f32>,
}

impl std::fmt::Debug for Resampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resampler")
            .field("rate_in", &self.rate_in)
            .field("rate_out", &self.rate_out)
            .field("channels", &self.channels)
            .field("taken", &self.taken)
            .field("given", &self.given)
            .finish_non_exhaustive()
    }
}

impl Resampler {
    /// A resampler from `rate_in` to `rate_out` Hz for `channels` channels, within `limits`: its
    /// FFT blocks are as long as a whole number of the rates' smallest common block (the rates
    /// divided by their greatest common divisor), so rates with little in common, such as
    /// 44,100 and 44,101 Hz, need blocks of a second or more, which `max_allocation` bounds.
    /// Fails as unsupported for a rate of 0 or no channels.
    pub fn new(rate_in: u32, rate_out: u32, channels: u8, limits: &Limits) -> Result<Self, Error> {
        if rate_in == 0 || rate_out == 0 || channels == 0 {
            return Err(Error::Unsupported {
                at: 0,
                what: "a rate of 0 or no channels",
            });
        }
        let (block_in, block_out) = Self::blocks(rate_in, rate_out);
        let fft_frames = block_in + block_out;
        // Each channel keeps about three blocks of each side as `f32`s, and the FFT plans a few
        // complex buffers of each size.
        let bytes = fft_frames * (u64::from(channels) * 12 + 32);
        limits.allocation(bytes, 0)?;
        let channels = usize::from(channels);
        let fft = Fft::<f32>::new_custom(
            rate_in as usize,
            rate_out as usize,
            usize::try_from(block_in).map_err(|_| unsupported())?,
            1,
            channels,
            WindowFunction::BlackmanHarris2,
            FixedSync::Both,
        )
        .map_err(|_| unsupported())?;
        let (chunk_in, chunk_out) = (fft.input_frames_next(), fft.output_frames_next());
        Ok(Self {
            skip: fft.output_delay(),
            fft,
            rate_in,
            rate_out,
            channels,
            chunk_in,
            chunk_out,
            pending: vec![0.0; chunk_in * channels],
            held: 0,
            output: vec![0.0; chunk_out * channels],
            taken: 0,
            given: 0,
            scratch: Vec::new(),
        })
    }

    /// The samples per channel of each FFT block from `rate_in` to `rate_out` Hz, input and
    /// output, for rates above 0. A resampler started a whole number of input blocks into a
    /// stream hands out, from its second block on, the same samples as one started at the
    /// stream's first, as many output blocks later: each block's output follows from that block
    /// and the one before.
    pub fn blocks(rate_in: u32, rate_out: u32) -> (u64, u64) {
        let common = gcd(rate_in, rate_out).max(1);
        let (step_in, step_out) = (u64::from(rate_in / common), u64::from(rate_out / common));
        // An even number of common blocks makes both FFT sizes even, so the resampler's delay,
        // half the input block at the output rate, is a whole number of output samples, and
        // dropping it leaves the output exactly in time; with odd sizes it lands half a sample
        // off.
        let blocks = (CHUNK as u64)
            .div_ceil(step_in.min(step_out).max(1))
            .next_multiple_of(2);
        (blocks * step_in, blocks * step_out)
    }

    /// Resamples a float block at the input rate and the resampler's channel count, handing each
    /// block of output to `each` as it's made: none until a whole chunk of input has come. A
    /// sample that isn't a finite number, or is 96 dB or more over full scale, is refused.
    pub fn push(
        &mut self,
        block: &FloatBlock<'_>,
        each: &mut impl FnMut(FloatBlock<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.check(block.sample_rate, block.channels)?;
        let samples = block
            .len
            .checked_mul(self.channels)
            .and_then(|n| block.samples.get(..n))
            .ok_or(self.short_block())?;
        if !samples.iter().all(|s| s.abs() < MAX_FLOAT) {
            return Err(Error::Invalid {
                at: self.taken,
                what: "a sample that isn't a number or is 96 dB over full scale",
            });
        }
        self.take(samples, block.len, each)
    }

    /// Resamples an integer block, as [`push`](Resampler::push) does a float one; samples are
    /// scaled to −1 to just under 1.
    pub fn push_int(
        &mut self,
        block: &Block<'_>,
        each: &mut impl FnMut(FloatBlock<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.check(block.sample_rate, block.channels)?;
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        for c in 0..self.channels {
            scratch.extend(block.channel_f32(c).ok_or(self.short_block())?);
        }
        let result = self.take(&scratch, block.len, each);
        self.scratch = scratch;
        result
    }

    /// Hands out the rest of the output: what the input still waiting and the resampler's delay
    /// hold, up to ⌈input samples × output rate ÷ input rate⌉ samples per channel in all. More
    /// input after it starts a new stream's worth of timing, so a host makes a new resampler
    /// instead.
    pub fn finish(
        &mut self,
        each: &mut impl FnMut(FloatBlock<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let wanted = self.wanted();
        while self.given < wanted {
            let start = self.held;
            for c in 0..self.channels {
                let from = c * self.chunk_in;
                if let Some(rest) = self.pending.get_mut(from + start..from + self.chunk_in) {
                    rest.fill(0.0);
                }
            }
            self.held = self.chunk_in;
            self.run(wanted, each)?;
        }
        Ok(())
    }

    /// Output samples per channel the input so far gives in all, as ffmpeg counts them.
    pub fn wanted(&self) -> u64 {
        let total = u128::from(self.taken) * u128::from(self.rate_out);
        u64::try_from(total.div_ceil(u128::from(self.rate_in))).unwrap_or(u64::MAX)
    }

    fn check(&self, sample_rate: u32, channels: u8) -> Result<(), Error> {
        if sample_rate != self.rate_in || usize::from(channels) != self.channels {
            return Err(Error::Invalid {
                at: self.taken,
                what: "a block whose sample rate or channels differ from the resampler's",
            });
        }
        Ok(())
    }

    fn short_block(&self) -> Error {
        Error::Invalid {
            at: self.taken,
            what: "a block with fewer samples than it says",
        }
    }

    /// Copies `len` samples per channel of planar `samples` into chunks, resampling each chunk
    /// as it fills.
    fn take(
        &mut self,
        samples: &[f32],
        len: usize,
        each: &mut impl FnMut(FloatBlock<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut done = 0;
        while done < len {
            let count = (self.chunk_in - self.held).min(len - done);
            for c in 0..self.channels {
                let from = samples.get(c * len + done..c * len + done + count);
                let to_at = c * self.chunk_in + self.held;
                let to = self.pending.get_mut(to_at..to_at + count);
                if let (Some(from), Some(to)) = (from, to) {
                    to.copy_from_slice(from);
                }
            }
            done += count;
            self.held += count;
            self.taken += count as u64;
            if self.held == self.chunk_in {
                self.run(u64::MAX, each)?;
            }
        }
        Ok(())
    }

    /// Resamples the full chunk in `pending` and hands out its output, past the delay still to
    /// drop and up to `limit` samples per channel in all.
    fn run(
        &mut self,
        limit: u64,
        each: &mut impl FnMut(FloatBlock<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let failed = Error::Invalid {
            at: self.taken,
            what: "a chunk the resampler couldn't take",
        };
        let input = SequentialSlice::new(self.pending.as_slice(), self.channels, self.chunk_in)
            .map_err(|_| failed.clone())?;
        let mut output =
            SequentialSlice::new_mut(self.output.as_mut_slice(), self.channels, self.chunk_out)
                .map_err(|_| failed.clone())?;
        let (_, written) = self
            .fft
            .process_into_buffer(&input, &mut output, None)
            .map_err(|_| failed)?;
        self.held = 0;
        let drop = self.skip.min(written);
        self.skip -= drop;
        let room = usize::try_from(limit.saturating_sub(self.given)).unwrap_or(usize::MAX);
        let len = (written - drop).min(room);
        if len == 0 {
            return Ok(());
        }
        if len != self.chunk_out {
            for c in 0..self.channels {
                let from = c * self.chunk_out + drop;
                self.output.copy_within(from..from + len, c * len);
            }
        }
        self.given += len as u64;
        each(FloatBlock {
            sample_rate: self.rate_out,
            channels: self.channels as u8,
            len,
            samples: self.output.get(..len * self.channels).unwrap_or_default(),
        })
    }
}

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a pair of rates the resampler doesn't take",
    }
}

/// The greatest common divisor of two rates.
fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests;
