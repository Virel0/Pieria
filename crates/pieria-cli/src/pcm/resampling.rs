//! Resampling a window: the resampler fed from the [`Lead`], so its outputs fall on the output
//! rate's steps from the window's start, those before the window dropped and those past its
//! length left out.

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};
use pieria_resample::Resampler;

use super::shape::write_floats;
use super::window::Lead;

/// Outputs' worth of input fed past a window's end, at least as many input samples: past the
/// longest the resampler's filter reaches, half an FFT block of at least 1,024 samples a side.
const MARGIN: u64 = 2_048;

/// The resampler and what is kept of its output.
pub(super) struct Resampling {
    resampler: Resampler,
    lead: Lead,
    rate_out: u32,
    channels: u8,
    /// Input samples to feed from the lead on, at most.
    feed: u64,
    /// Outputs still to drop before the window's first.
    skip: u64,
    /// Outputs still wanted, if the window ends.
    left: Option<u64>,
    /// Silence fed before a stream that starts after the lead, reused.
    silence: Vec<f32>,
}

impl Resampling {
    /// Resampling from `rate_in` to `rate_out` of `channels` channels, fed from `lead`, keeping
    /// `left` outputs (or all).
    pub(super) fn new(
        rate_in: u32,
        rate_out: u32,
        channels: u8,
        lead: Lead,
        left: Option<u64>,
    ) -> Result<Self, Error> {
        // Enough input for every output wanted, and as much again as the resampler's filter
        // reaches past them, so the last outputs come from the audio after the window rather
        // than from silence, as ffmpeg's do.
        let feed = left.map_or(u64::MAX, |left| {
            let outputs = u128::from(lead.before.saturating_add(left).saturating_add(MARGIN));
            let inputs = (outputs * u128::from(rate_in)).div_ceil(u128::from(rate_out));
            u64::try_from(inputs.max(u128::from(MARGIN)) + 1).unwrap_or(u64::MAX)
        });
        Ok(Self {
            resampler: Resampler::new(rate_in, rate_out, channels, &Limits::default())?,
            lead,
            rate_out,
            channels,
            feed,
            skip: lead.before,
            left,
            silence: Vec::new(),
        })
    }

    /// The input positions fed: from the lead's, as far as the outputs wanted need.
    pub(super) fn span(&self) -> (i64, i64) {
        let feed = i64::try_from(self.feed).unwrap_or(i64::MAX);
        (self.lead.from, self.lead.from.saturating_add(feed))
    }

    /// Feeds `samples` of silence at `rate` first, for a stream whose first sample comes after
    /// the lead: its outputs before that sample are dropped, as ffmpeg writes nothing before a
    /// stream's audio, and count against the window's length.
    pub(super) fn pad(&mut self, samples: u64, rate: u32) -> Result<(), Error> {
        let before = (u128::from(samples) * u128::from(self.rate_out)).div_ceil(u128::from(rate));
        let before = u64::try_from(before).unwrap_or(u64::MAX);
        let extra = before.saturating_sub(self.skip);
        self.skip = self.skip.max(before);
        self.left = self.left.map(|l| l.saturating_sub(extra));
        let mut left = samples;
        while left > 0 {
            let len = left.min(4096);
            let n = usize::try_from(len).unwrap_or(0);
            self.silence.clear();
            self.silence.resize(n * usize::from(self.channels), 0.0);
            let block = FloatBlock {
                sample_rate: rate,
                channels: self.channels,
                len: n,
                samples: &self.silence,
            };
            let skip = &mut self.skip;
            self.resampler.push(&block, &mut |b| {
                *skip = skip.saturating_sub(b.len as u64);
                Ok(())
            })?;
            left -= len;
        }
        Ok(())
    }

    /// Resamples `len` samples a channel of `planar` at `rate`, appending what the window keeps
    /// of the output to `bytes`, as `f32` where `float` says, else 16-bit.
    pub(super) fn push(
        &mut self,
        planar: &[f32],
        len: usize,
        rate: u32,
        float: bool,
        bytes: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let block = FloatBlock {
            sample_rate: rate,
            channels: self.channels,
            len,
            samples: planar,
        };
        let (skip, left, channels) = (&mut self.skip, &mut self.left, self.channels);
        self.resampler.push(&block, &mut |b| {
            keep(&b, skip, left, channels, float, bytes);
            Ok(())
        })
    }

    /// Appends what the window keeps of the resampler's last outputs to `bytes`.
    pub(super) fn finish(&mut self, float: bool, bytes: &mut Vec<u8>) -> Result<(), Error> {
        let (skip, left, channels) = (&mut self.skip, &mut self.left, self.channels);
        self.resampler.finish(&mut |b| {
            keep(&b, skip, left, channels, float, bytes);
            Ok(())
        })
    }
}

/// Appends what the window keeps of resampled block `b` to `bytes`: after the outputs still to
/// drop, up to those still wanted.
fn keep(
    b: &FloatBlock<'_>,
    skip: &mut u64,
    left: &mut Option<u64>,
    channels: u8,
    float: bool,
    bytes: &mut Vec<u8>,
) {
    let len = b.len as u64;
    let dropped = (*skip).min(len);
    *skip -= dropped;
    let taken = (len - dropped).min(left.unwrap_or(u64::MAX));
    if let Some(l) = left.as_mut() {
        *l -= taken;
    }
    if taken == 0 {
        return;
    }
    let (from, n) = (dropped as usize, taken as usize);
    let mut part = Vec::with_capacity(n * usize::from(channels));
    for c in 0..usize::from(channels) {
        let channel = b.channel(c).unwrap_or_default();
        part.extend_from_slice(channel.get(from..from + n).unwrap_or_default());
    }
    write_floats(&part, channels, !float, bytes);
}
