//! Where decoded blocks go: through the container's trim, which drops an encoder's delay at the
//! start and its padding at the end, to the caller.

use std::ops::ControlFlow;

use pieria_core::Error;
use pieria_core::audio::{Block, FloatBlock};
use pieria_pcm::Audio;

/// The caller's function, given each block and the speaker of each of its channels.
pub(crate) type Each<'a> = dyn FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error> + 'a;

/// Samples per channel to drop at the start, and how many to keep after them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Dropped first.
    pub(crate) skip: u64,
    /// Kept after them; `None` keeps the rest.
    pub(crate) keep: Option<u64>,
}

/// Hands blocks to the caller through a [`Trim`], counting what it hands out.
pub(crate) struct Sink<'a, 'f> {
    each: &'a mut Each<'f>,
    trim: Trim,
    /// Samples per channel handed out.
    pub(crate) samples: u64,
    /// Whether the caller, or the trim's end, has stopped the stream.
    pub(crate) stopped: bool,
    /// Samples per channel to drop from the end of the next block, and the most of it to keep.
    tail: u64,
    most: Option<u64>,
    /// The rate the trim and cuts count samples at, where the decoded rate may differ from it,
    /// and once the first block came, the two: (decoded, counted).
    counted_at: Option<u32>,
    ratio: Option<(u64, u64)>,
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl<'a, 'f> Sink<'a, 'f> {
    pub(crate) fn new(each: &'a mut Each<'f>, trim: Trim) -> Self {
        Self {
            each,
            trim,
            samples: 0,
            stopped: false,
            tail: 0,
            most: None,
            counted_at: None,
            ratio: None,
            ints: Vec::new(),
            floats: Vec::new(),
        }
    }

    /// Drops `samples` samples per channel from the end of the next block, and keeps at most
    /// `most` of it: a container's word that the packet being decoded ends in padding, or how
    /// long it lasts.
    pub(crate) fn cut_next(&mut self, samples: u64, most: Option<u64>) {
        self.tail = samples;
        self.most = most;
    }

    /// Says that the trim and the cuts count samples at `rate`, which the decoded blocks may
    /// not have: as HE-AAC's SBR doubles a core rate the container gives. The first block's
    /// rate then scales them all.
    pub(crate) fn counted_at(&mut self, rate: u32) {
        self.counted_at = Some(rate);
    }

    /// `samples` counted at the container's rate, at the decoded rate.
    fn scaled(&self, samples: u64) -> u64 {
        match self.ratio {
            Some((decoded, counted)) if decoded != counted => {
                let n = u128::from(samples) * u128::from(decoded) / u128::from(counted.max(1));
                u64::try_from(n).unwrap_or(u64::MAX)
            }
            _ => samples,
        }
    }

    /// Hands out what the trim keeps of `audio`, whose channels feed `speakers`, and says
    /// whether to go on.
    pub(crate) fn send(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
    ) -> Result<ControlFlow<()>, Error> {
        if self.stopped {
            return Ok(ControlFlow::Break(()));
        }
        if let (Some(counted), None) = (self.counted_at, self.ratio) {
            let decoded = match audio {
                Audio::Int(b) => b.sample_rate,
                Audio::Float(b) => b.sample_rate,
            };
            self.ratio = Some((u64::from(decoded), u64::from(counted)));
            self.trim.skip = self.scaled(self.trim.skip);
            self.trim.keep = self.trim.keep.map(|k| self.scaled(k));
        }
        let whole = audio.len() as u64;
        let tail = std::mem::take(&mut self.tail);
        let tail = self.scaled(tail);
        let cut = whole - tail.min(whole);
        let most = self.most.take().map(|m| self.scaled(m));
        let len = most.map_or(cut, |most| cut.min(most));
        let dropped = self.trim.skip.min(len);
        self.trim.skip -= dropped;
        let left = self.trim.keep.map_or(u64::MAX, |k| k - self.samples.min(k));
        let taken = (len - dropped).min(left);
        if taken > 0 {
            let flow = if dropped == 0 && taken == whole {
                (self.each)(audio, speakers)?
            } else {
                // Both fit in `usize`, being at most the block's length.
                let (from, to) = (dropped as usize, (dropped + taken) as usize);
                let part = slice(&mut self.ints, &mut self.floats, audio, from, to);
                (self.each)(&part, speakers)?
            };
            self.samples += taken;
            if flow.is_break() {
                self.stopped = true;
            }
        }
        if self.trim.keep.is_some_and(|k| self.samples >= k) {
            self.stopped = true;
        }
        Ok(if self.stopped {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }
}

/// Samples `from` to `to` of every channel of `audio`, copied into `ints` or `floats`.
fn slice<'b>(
    ints: &'b mut Vec<i32>,
    floats: &'b mut Vec<f32>,
    audio: &Audio<'_>,
    from: usize,
    to: usize,
) -> Audio<'b> {
    match audio {
        Audio::Int(block) => {
            ints.clear();
            for c in 0..usize::from(block.channels) {
                let samples = block.channel(c).unwrap_or_default();
                ints.extend(samples.get(from..to).unwrap_or_default());
            }
            Audio::Int(Block {
                len: to - from,
                samples: ints,
                ..*block
            })
        }
        Audio::Float(block) => {
            floats.clear();
            for c in 0..usize::from(block.channels) {
                let samples = block.channel(c).unwrap_or_default();
                floats.extend(samples.get(from..to).unwrap_or_default());
            }
            Audio::Float(FloatBlock {
                len: to - from,
                samples: floats,
                ..*block
            })
        }
    }
}

#[cfg(test)]
mod tests;
