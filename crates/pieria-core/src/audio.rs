//! Decoded audio as every decoder hands it out: a block at a time, planar (each channel's
//! samples together), borrowed from the decoder, which reuses its buffers for the next block.
//! Lossless codecs give [`Block`]s of `i32` samples at the stream's bit depth; float sources give
//! [`FloatBlock`]s. `docs/decisions/pcm-output.md` says why.

/// Integer audio: `len` samples for each channel, planar, as signed integers of
/// `bits_per_sample` bits. The decoder that hands it out says what order its channels are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block<'a> {
    /// Samples per second; 0 for content that isn't audio.
    pub sample_rate: u32,
    /// Bits per sample, 1 to 32: every sample lies from −2^(bits − 1) to 2^(bits − 1) − 1.
    pub bits_per_sample: u8,
    /// How many channels, at least 1.
    pub channels: u8,
    /// Samples per channel.
    pub len: usize,
    /// The samples: channel 0's `len`, then channel 1's, and so on.
    pub samples: &'a [i32],
}

/// Floating-point audio: `len` samples for each channel, planar, where −1 to 1 is full scale;
/// samples may go past it, as float sources allow. The decoder that hands it out says what order
/// its channels are in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatBlock<'a> {
    /// Samples per second.
    pub sample_rate: u32,
    /// How many channels, at least 1.
    pub channels: u8,
    /// Samples per channel.
    pub len: usize,
    /// The samples: channel 0's `len`, then channel 1's, and so on.
    pub samples: &'a [f32],
}

impl<'a> Block<'a> {
    /// Channel `index`'s samples.
    pub fn channel(&self, index: usize) -> Option<&'a [i32]> {
        channel(self.samples, self.channels, self.len, index)
    }

    /// Channel `index`'s samples as numbers from −1 to just under 1, for analysis such as
    /// loudness. 32-bit samples lose their lowest bits to `f32`'s precision.
    pub fn channel_f32(&self, index: usize) -> Option<impl Iterator<Item = f32> + 'a> {
        let shift = u32::from(self.bits_per_sample.clamp(1, 32)) - 1;
        let scale = (1.0 / f64::from(1u32 << shift)) as f32;
        Some(self.channel(index)?.iter().map(move |&s| s as f32 * scale))
    }

    /// Appends the block's samples to `out`, interleaved: the first sample of every channel, then
    /// the second, and so on.
    pub fn interleave(&self, out: &mut Vec<i32>) {
        interleave(self.samples, self.channels, self.len, out);
    }
}

impl<'a> FloatBlock<'a> {
    /// Channel `index`'s samples.
    pub fn channel(&self, index: usize) -> Option<&'a [f32]> {
        channel(self.samples, self.channels, self.len, index)
    }

    /// Appends the block's samples to `out`, interleaved: the first sample of every channel, then
    /// the second, and so on.
    pub fn interleave(&self, out: &mut Vec<f32>) {
        interleave(self.samples, self.channels, self.len, out);
    }
}

/// Channel `index` of planar `samples` of `channels` channels, `len` per channel.
fn channel<T>(samples: &[T], channels: u8, len: usize, index: usize) -> Option<&[T]> {
    if index >= usize::from(channels) {
        return None;
    }
    let start = index.checked_mul(len)?;
    samples.get(start..start.checked_add(len)?)
}

/// Appends planar `samples` of `channels` channels, `len` each, to `out`, interleaved.
fn interleave<T: Copy + Default>(samples: &[T], channels: u8, len: usize, out: &mut Vec<T>) {
    let count = usize::from(channels);
    let start = out.len();
    out.resize(start + len * count, T::default());
    let to = out.get_mut(start..).unwrap_or_default();
    for c in 0..count {
        let from = channel(samples, channels, len, c).unwrap_or_default();
        let slots = to.iter_mut().skip(c).step_by(count);
        for (slot, &s) in slots.zip(from) {
            *slot = s;
        }
    }
}

#[cfg(test)]
mod tests;
