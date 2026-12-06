//! Applying the weights to planar blocks.

use pieria_core::Error;
use pieria_core::audio::{Block, FloatBlock};

use crate::matrix::{Layout, Levels, assumed, weights};

/// The fixed point of 16-bit mixing: weights in 32768ths.
const ONE: f64 = 32768.0;

/// A fold-down from one stream's channels to a layout's.
#[derive(Debug, Clone)]
pub struct Downmix {
    inputs: usize,
    to: Layout,
    /// Row by row, output by output, as `f32`, which is how ffmpeg holds them for floats.
    floats: Vec<f32>,
    /// The same in 32768ths, rounded, for 16-bit samples.
    fixed: Vec<i64>,
}

impl Downmix {
    /// A fold-down of channels feeding `speakers` (`pieria_probe::speakers` bits; all 0 where
    /// the stream doesn't say, for the counts ffmpeg assumes speakers for) to `to`, with
    /// `levels`; scaled down so no output passes full scale where `normalize` says, as ffmpeg
    /// scales for integer output or with `rematrix_maxval=1`. Unsupported for speakers it
    /// doesn't place, or for fewer inputs than outputs.
    pub fn new(
        speakers: &[u32],
        to: Layout,
        levels: Levels,
        normalize: bool,
    ) -> Result<Self, Error> {
        let unsupported = |what| Error::Unsupported { at: 0, what };
        let speakers = if speakers.iter().all(|&s| s == 0) {
            assumed(speakers.len()).ok_or(unsupported("channels whose speakers aren't known"))?
        } else {
            speakers
        };
        if speakers.len() < to.speakers().len() {
            return Err(unsupported("a downmix to more channels than there are"));
        }
        let w = weights(speakers, to, levels, normalize)?;
        Ok(Self {
            inputs: speakers.len(),
            to,
            floats: w.iter().map(|&c| c as f32).collect(),
            fixed: w.iter().map(|&c| (c * ONE).round() as i64).collect(),
        })
    }

    /// The speakers of the output's channels, in order.
    pub fn speakers(&self) -> &'static [u32] {
        self.to.speakers()
    }

    /// Output channels.
    pub fn channels(&self) -> usize {
        self.to.speakers().len()
    }

    /// Mixes `input`, planar, into `out`, planar: each output the sum of its weighted inputs,
    /// each product taken in `f32` as ffmpeg's are and summed in `f64`.
    pub fn floats(&self, input: &FloatBlock<'_>, out: &mut Vec<f32>) {
        let n = input.len;
        out.clear();
        out.resize(self.channels() * n, 0.0);
        let mut sums = vec![0f64; n];
        for (row, to) in self
            .floats
            .chunks(self.inputs)
            .zip(out.chunks_mut(n.max(1)))
        {
            sums.fill(0.0);
            for (c, &w) in row.iter().enumerate() {
                if w == 0.0 {
                    continue;
                }
                let from = input.channel(c).unwrap_or_default();
                for (s, &x) in sums.iter_mut().zip(from) {
                    *s += f64::from(x * w);
                }
            }
            for (o, &s) in to.iter_mut().zip(&sums) {
                *o = s as f32;
            }
        }
    }

    /// Mixes integer `input`, planar, into `out`, planar, and gives the output's bit depth:
    /// 16 for inputs of up to 16 bits, 24 for up to 24, else 32, held within it. Up to 16 bits,
    /// as ffmpeg's 16-bit path: the samples moved up to 16 bits, each output
    /// `(Σ x · w + 2^14) >> 15` with weights in 32768ths. Wider, as its 32-bit path: the
    /// samples moved up to 32 bits, the products and sums in floats, rounded to the nearest
    /// integer, then for 24 bits shifted down by 8, as ffmpeg's ALAC encoder takes them.
    pub fn integers(&self, input: &Block<'_>, out: &mut Vec<i32>) -> u8 {
        let n = input.len;
        let bits = u32::from(input.bits_per_sample).clamp(1, 32);
        out.clear();
        out.resize(self.channels() * n, 0);
        let wide = bits > 16;
        let up = if wide { 32 - bits } else { 16 - bits };
        let (depth, down) = match bits {
            0..=16 => (16, 0),
            17..=24 => (24, 8),
            _ => (32, 0),
        };
        for (r, to) in out.chunks_mut(n.max(1)).enumerate() {
            let mut sums = vec![0f64; n];
            let mut fixed = vec![0i64; n];
            for c in 0..self.inputs {
                let at = r * self.inputs + c;
                let from = input.channel(c).unwrap_or_default();
                if wide {
                    let w = self.floats.get(at).copied().unwrap_or(0.0);
                    if w != 0.0 {
                        for (s, &x) in sums.iter_mut().zip(from) {
                            *s += f64::from(((x << up) as f32) * w);
                        }
                    }
                } else {
                    let w = self.fixed.get(at).copied().unwrap_or(0);
                    if w != 0 {
                        for (s, &x) in fixed.iter_mut().zip(from) {
                            *s += i64::from(x << up) * w;
                        }
                    }
                }
            }
            for (i, o) in to.iter_mut().enumerate() {
                *o = if wide {
                    let v = sums.get(i).copied().unwrap_or(0.0).round_ties_even();
                    (v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32) >> down
                } else {
                    let v = (fixed.get(i).copied().unwrap_or(0) + (1 << 14)) >> 15;
                    v.clamp(-32768, 32767) as i32
                };
            }
        }
        depth
    }
}

#[cfg(test)]
mod tests;
