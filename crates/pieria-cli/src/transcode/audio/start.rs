//! Where a run's audio starts.
//!
//! A run from the first segment converts the stream from the first segment's start, and its
//! encoder's frame k is shown at that start plus `(k - 1) × 1,024` samples. A run from a later
//! segment keeps that grid without encoding all of it: its encoder starts a run-in of
//! [`RUN_IN`] frames or a little more before the first frame it sends, on a frame of the grid
//! whose number is a multiple of the encoder's batch, numbered as that frame
//! (`Encoder::numbered_from`), so its frames are planned in the same batches with the same shares
//! of the bit rate. The frames of the run-in are encoded and not sent, so the run adds no
//! priming frame of its own. Where the audio is resampled, the resampler starts on one of its
//! blocks counted from the first segment's start, so it makes the same samples, and the few
//! before the encoder's first frame are dropped.

use pieria_aac::encoder::BATCH;
use pieria_audio::Audio;
use pieria_core::audio::{Block, FloatBlock};
use pieria_resample::Resampler;

use super::super::hls::ticks;
use super::{FRAME, floats};

/// Frames a run from a later segment encodes and leaves out before the first frame it sends,
/// at least. Measured (`docs/benchmarks/2026-12-19-audio-run-in.md`): after this many, the
/// frames sent were the full run's in 794 of 800 stereo starts; twice as many barely did better.
pub(crate) const RUN_IN: u64 = 512;

/// Where a run's audio is cut, and where its own frames start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    /// The first segment's start, whichever segment the run starts at: the frames count from
    /// there, so every run's frames fall where the full run's do.
    pub(crate) from_ns: i64,
    /// For a run from a later segment, that segment's start: the frames shown before it
    /// belong to earlier segments and aren't sent.
    pub(crate) later_ns: Option<i64>,
    /// For a run from a later segment, the frames encoded and left out before the first it
    /// sends ([`Start`]).
    pub(crate) run_in: u64,
    /// Whether one whole file is written, which a source cut short fails: elsewhere the sound
    /// ends where the source does.
    pub(crate) whole: bool,
}

impl Run {
    /// A run from segment `from` of those starting at `starts`.
    pub(crate) fn of(starts: &[i64], from: usize) -> Self {
        Self {
            from_ns: starts.first().copied().unwrap_or(0),
            later_ns: starts.get(from).copied().filter(|_| from > 0),
            run_in: RUN_IN,
            whole: false,
        }
    }

    /// A run beside copied video, which takes the stream from its first sample, at `zero_ns`:
    /// one whose video starts at `later_ns` leaves out the frames shown before it.
    pub(crate) fn beside_copied(zero_ns: i64, later_ns: Option<i64>) -> Self {
        Self {
            from_ns: zero_ns,
            later_ns,
            run_in: RUN_IN,
            whole: false,
        }
    }
}

/// Where a run cuts its audio and starts its encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Start {
    /// Samples at the source's rate before the full run's first: dropped by every run.
    pub(crate) before: u64,
    /// Samples at the source's rate dropped before the rest are converted: `before`, and in a
    /// later run those before its run-in.
    pub(crate) cut: u64,
    /// Samples at the encoder's rate dropped between the resampler and the encoder.
    pub(crate) trim: u64,
    /// The number of the encoder's first frame on the full run's grid.
    pub(crate) frame: u64,
}

impl Start {
    /// Where `run` starts with a run-in of `run_in` frames, the stream's first sample at
    /// `zero_ns`, decoded at `source` Hz and encoded at `coded` Hz.
    pub(crate) fn of(run: Run, zero_ns: i64, run_in: u64, (source, coded): (u32, u32)) -> Self {
        let samples = |ns: i64, rate| u64::try_from(ticks(ns, rate)).unwrap_or(0);
        let before = samples(run.from_ns.saturating_sub(zero_ns).max(0), source);
        let start_ns = run.from_ns.max(zero_ns);
        // Frame k is shown at the start plus (k - 1) frames: the first shown at or after the
        // later segment's start, or the one before it.
        let first = run.later_ns.map_or(0, |later_ns| {
            let after = ticks(later_ns, coded) - ticks(start_ns, coded);
            u64::try_from(after.div_euclid(i64::from(FRAME)) + 1).unwrap_or(0)
        });
        let batch = BATCH as u64;
        let frame = first.saturating_sub(run_in) / batch * batch;
        let at = frame * u64::from(FRAME);
        let (cut, trim) = if source == coded {
            (before + at, 0)
        } else {
            let (block_in, block_out) = Resampler::blocks(source, coded);
            let blocks = at / block_out.max(1);
            (before + blocks * block_in, at - blocks * block_out)
        };
        Self {
            before,
            cut,
            trim,
            frame,
        }
    }
}

/// `block` without the samples, of the `trim` still to drop, it starts with; copied into `out`
/// when there are any.
pub(super) fn trim_block<'a>(
    block: FloatBlock<'a>,
    trim: &mut u64,
    out: &'a mut Vec<f32>,
) -> FloatBlock<'a> {
    let skip = usize::try_from(*trim).unwrap_or(usize::MAX).min(block.len);
    if skip == 0 {
        return block;
    }
    *trim -= skip as u64;
    floats(&Audio::Float(block), skip, out);
    FloatBlock {
        len: block.len - skip,
        samples: out,
        ..block
    }
}

/// Room for a block without its first samples.
#[derive(Default)]
pub(super) struct Kept {
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl Kept {
    /// `audio` without each channel's first `skip` samples, copied where there are any.
    pub(super) fn after<'a>(&'a mut self, audio: Audio<'a>, skip: usize) -> Audio<'a> {
        if skip == 0 {
            return audio;
        }
        match audio {
            Audio::Int(b) => {
                without(b.samples, (b.len, skip), &mut self.ints);
                Audio::Int(Block {
                    len: b.len - skip,
                    samples: &self.ints,
                    ..b
                })
            }
            Audio::Float(b) => {
                without(b.samples, (b.len, skip), &mut self.floats);
                Audio::Float(FloatBlock {
                    len: b.len - skip,
                    samples: &self.floats,
                    ..b
                })
            }
        }
    }
}

/// `samples`, planar with `len` a channel, without each channel's first `skip`, into `out`.
fn without<T: Copy>(samples: &[T], (len, skip): (usize, usize), out: &mut Vec<T>) {
    out.clear();
    for channel in samples.chunks_exact(len.max(1)) {
        out.extend_from_slice(channel.get(skip..).unwrap_or_default());
    }
}
