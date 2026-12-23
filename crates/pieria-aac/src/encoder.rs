//! Encoding AAC LC, written from the decoder's observations: the syntax
//! `docs/observations/aac-syntax.md` records and the tables the decoder measured, run backwards.
//! The psychoacoustic model is `pieria-mp3`'s encoder's, laid over AAC's bands; the block
//! switching, the bit allocation and the rate control are this encoder's own
//! (`docs/decisions/aac-encoder.md`).
//!
//! An [`Encoder`] takes planar `f32` blocks of any length, full scale at 1, in the order the frames
//! code their channels ([`Settings::channels`]), and hands out each frame as a raw data block (an
//! MP4 sample, set up by [`Settings::audio_specific_config`]) or, with [`Encoder::adts`], behind
//! an ADTS header. The decoded stream runs [`DELAY`] samples behind the input; [`Encoder::finish`]
//! pads the end with silence until every sample given has come out.

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};

mod analysis;
mod channel;
mod codes;
mod frame;
mod mdct;
mod noise;
mod output;
mod parallel;
mod psycho;
mod quantize;
mod sections;
mod settings;
mod tns;
mod transient;
mod writer;

pub use settings::{Rate, Settings};

use analysis::Analysed;
use frame::{Prepared, code, prepare};
use mdct::{LINES, LONG, SHAPE, SHORT, SPAN, Transform};
use output::{Output, Planner};
use settings::LFE_BANDWIDTH;
use transient::{BEFORE, attacks, groups, sequence};

use crate::ics::Info;
use crate::program::Element;

/// Samples the decoded stream runs behind the input: one frame, as the first frame's transform
/// starts a frame before the input.
pub const DELAY: usize = 1024;

/// Samples kept before a batch's first frame's span: the window sequences read attacks two
/// frames back.
const KEEP: usize = 2 * LINES + BEFORE;

/// Samples needed after a batch's last frame's span starts: its span and the attacks two frames
/// on.
const AHEAD: usize = 2 * LINES + 1600;

/// Frames coded together, on however many threads: the bits each is given are planned from the
/// buffer its batch starts with, so a batch of the same size on any number of threads makes the
/// same bytes. About 0.37 s at 44.1 kHz. An encoder started part way into a stream
/// ([`Encoder::numbered_from`]) plans its batches as one given the whole stream does only when it
/// starts on a multiple of this.
pub const BATCH: usize = 16;

/// What a finished stream holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    /// Frames written.
    pub frames: u64,
    /// Samples per channel given.
    pub samples: u64,
}

/// Encodes audio to AAC frames, a block at a time.
#[derive(Debug)]
pub struct Encoder {
    settings: Settings,
    threads: usize,
    planner: Planner,
    output: Output,
    /// Each channel's samples, from `KEEP` before the next batch's first frame's span on.
    pcm: Vec<Vec<f32>>,
    /// Samples per channel given so far.
    given: u64,
    /// Where the next batch's searches start: the last batch's last frame's offset.
    hint: i32,
    /// The number of the first frame: 0 unless started part way into a stream.
    first: u64,
}

impl Encoder {
    /// An encoder for the stream `settings` describe, on the calling thread. Its memory, about
    /// a megabyte, is checked against `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        Self::with_threads(settings, limits, Threads::ONE)
    }

    /// An encoder that codes the frames of a batch on `threads` threads at once, with the same
    /// bytes as on one (`docs/decisions/threads.md`).
    pub fn with_threads(
        settings: Settings,
        limits: &Limits,
        threads: Threads,
    ) -> Result<Self, Error> {
        settings.check()?;
        let channels = usize::from(settings.channels);
        let samples = KEEP + LINES * BATCH + AHEAD;
        // The samples held, and a batch's analysis: about 30 KB a frame and channel.
        let bytes = 4 * channels * samples + 30 * 1024 * BATCH * channels;
        limits.allocation(bytes as u64, 0)?;
        let mut pcm = vec![Vec::with_capacity(samples); channels];
        for p in &mut pcm {
            p.resize(KEEP + LINES, 0.0);
        }
        Ok(Self {
            settings,
            threads: threads.get(),
            planner: Planner::new(settings),
            output: Output::new(settings, false),
            pcm,
            given: 0,
            hint: 0,
            first: 0,
        })
    }

    /// Puts an ADTS header before every frame, as a raw `.aac` stream has them.
    /// Eight channels use ADTS configuration 7, which some players present as
    /// wide. For explicit side and rear pairs, use the raw frames with
    /// [`Settings::audio_specific_config`] in MP4.
    pub fn adts(mut self) -> Self {
        self.output = Output::new(self.settings, true).numbered_from(self.first);
        self
    }

    /// Numbers the frames from `frame`, for an encoder given a stream's samples from
    /// `frame × 1,024` on: each frame is then given the share of the bit rate that the frame of
    /// its number gets in an encoder given the whole stream, and, started on a multiple of
    /// [`BATCH`], frames are planned in the same batches. The first frame still starts a frame
    /// before the samples given, over silence; the bits saved and the planner's averages start
    /// afresh, and come to the whole stream's as the frames go on. Made for a new encoder, before
    /// its first block; ADTS headers ([`Encoder::adts`]) stay as they were asked for.
    pub fn numbered_from(mut self, frame: u64) -> Self {
        self.first = frame;
        self.planner = Planner::new(self.settings).numbered_from(frame);
        self.output = self.output.numbered_from(frame);
        self
    }

    /// The settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Adds `block`, which must have the settings' channels and sample rate; calls `each` with
    /// every frame it completes. Samples past full scale are clipped, and those that aren't
    /// numbers taken as silence.
    pub fn push(
        &mut self,
        block: &FloatBlock<'_>,
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let channels = usize::from(self.settings.channels);
        if usize::from(block.channels) != channels || block.sample_rate != self.settings.sample_rate
        {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block whose channels or sample rate differ from the encoder's",
            });
        }
        if channels
            .checked_mul(block.len)
            .is_none_or(|n| block.samples.len() < n)
        {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block with fewer samples than it says",
            });
        }
        let full = KEEP + BATCH * LINES + AHEAD;
        let mut done = 0;
        while done < block.len {
            let held = self.pcm.first().map_or(0, Vec::len);
            let take = (full - held).min(block.len - done);
            for (c, pcm) in self.pcm.iter_mut().enumerate() {
                let from = block
                    .samples
                    .get(c * block.len + done..c * block.len + done + take)
                    .unwrap_or_default();
                pcm.extend(
                    from.iter()
                        .map(|&f| if f.is_nan() { 0.0 } else { f.clamp(-1.0, 1.0) }),
                );
            }
            done += take;
            self.given += take as u64;
            if held + take == full {
                self.batch(BATCH, &mut each)?;
            }
        }
        Ok(())
    }

    /// Encodes what's left, padded with silence, in as many frames as it takes for every sample
    /// given to come out of a decoder after the [`DELAY`]; calls `each` with them.
    pub fn finish(
        mut self,
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<Summary, Error> {
        let needed = (self.given + DELAY as u64)
            .div_ceil(LINES as u64)
            .saturating_add(self.first);
        self.output.last(needed.saturating_sub(1));
        self.planner.last(needed.saturating_sub(1));
        while self.output.frames() < needed {
            let frames = (needed - self.output.frames()).min(BATCH as u64) as usize;
            for pcm in &mut self.pcm {
                pcm.resize(KEEP + BATCH * LINES + AHEAD, 0.0);
            }
            self.batch(frames, &mut each)?;
        }
        Ok(Summary {
            frames: self.output.frames() - self.first,
            samples: self.given,
        })
    }

    /// Codes the first `frames` frames held, writes them, and moves on past them.
    fn batch(
        &mut self,
        frames: usize,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let s = self.settings;
        let pcm: Vec<&[f32]> = self.pcm.iter().map(Vec::as_slice).collect();
        let infos = window_infos(&s, &pcm, frames);
        let prepared: Vec<Prepared> = parallel::runs(frames, self.threads, |run| {
            analyse_run(&s, &pcm, &infos, run)
        });
        let entropy: Vec<f32> = prepared.iter().map(|p| p.entropy).collect();
        let budgets = self.planner.plan(&entropy, self.output.saved());
        let hint = self.hint;
        let coded = parallel::runs(frames, self.threads, |run| {
            run.filter_map(|f| Some(code(&s, prepared.get(f)?, *budgets.get(f)?, hint)))
                .collect()
        });
        self.hint = coded.last().map_or(hint, |f| f.1);
        for (w, _) in coded {
            self.output.write(w, each)?;
        }
        for p in &mut self.pcm {
            p.drain(..frames * LINES);
        }
        Ok(())
    }
}

/// Each frame's window information, by frame of the batch, then channel: from the attacks in its
/// element's channels two frames either side; a pair's channels switch together, and the
/// low-frequency channel's frames are long.
fn window_infos(s: &Settings, pcm: &[&[f32]], frames: usize) -> Vec<Vec<Info>> {
    // Attacks in each channel, for frames two before the batch to two after.
    let flags: Vec<Vec<u8>> = pcm
        .iter()
        .map(|p| {
            (0..frames + 4)
                .map(|i| attacks(p, KEEP + LINES * i - 2 * LINES))
                .collect()
        })
        .collect();
    let mut out = vec![Vec::with_capacity(pcm.len()); frames];
    let mut first = 0;
    for &kind in s.elements() {
        let count = kind.channels();
        let element: Vec<u8> = (0..frames + 4)
            .map(|i| {
                let c = flags.get(first..first + count).unwrap_or_default();
                c.iter().fold(0, |a, f| a | f.get(i).copied().unwrap_or(0))
            })
            .collect();
        for (i, infos) in out.iter_mut().enumerate() {
            let wanted: [bool; 5] =
                std::array::from_fn(|k| element.get(i + k).is_some_and(|&f| f != 0));
            let sequence = if kind == Element::Low {
                LONG
            } else {
                sequence(&wanted)
            };
            let (groups, group_count) = if sequence == SHORT {
                groups(element.get(i + 2).copied().unwrap_or(0))
            } else {
                ([1, 0, 0, 0, 0, 0, 0, 0], 1)
            };
            let info = Info {
                sequence,
                shape: SHAPE as u8,
                max_sfb: 0,
                groups,
                group_count,
            };
            infos.extend(std::iter::repeat_n(info, count));
        }
        first += count;
    }
    out
}

/// Analyses and prepares the batch's frames `run`, from the samples held (the batch's first
/// frame's span at `KEEP`) and each frame's window information.
fn analyse_run(
    s: &Settings,
    pcm: &[&[f32]],
    infos: &[Vec<Info>],
    run: std::ops::Range<usize>,
) -> Vec<Prepared> {
    let index = s.rate_index().unwrap_or(4);
    let model = psycho::model(index);
    let nyquist = f64::from(s.sample_rate) / 2.0;
    let cut = |hz: f64| ((hz / nyquist).min(1.0) * LINES as f64).ceil() as usize;
    let top = |lines: usize| {
        let below = |ranges: &[(usize, usize)], n: usize| ranges.iter().filter(|r| r.0 < n).count();
        (
            below(&model.long.ranges, lines),
            below(&model.short.ranges, lines.div_ceil(8)),
        )
    };
    let lfe = s.elements().last() == Some(&Element::Low);
    let power = s.weight_power();
    let mut transform = Transform::default();
    let mut out = Vec::with_capacity(run.len());
    for f in run {
        let frame_infos = infos.get(f).map_or(&[][..], Vec::as_slice);
        let analysed: Vec<Analysed> = pcm
            .iter()
            .zip(frame_infos)
            .enumerate()
            .map(|(c, (p, &info))| {
                let low = lfe && c + 1 == pcm.len();
                let lines = cut(if low { LFE_BANDWIDTH } else { s.bandwidth() });
                let start = KEEP + LINES * f;
                let span = p.get(start..start + SPAN).unwrap_or_default();
                Analysed::weighted(model, &mut transform, span, info, top(lines), lines, power)
            })
            .collect();
        out.push(prepare(s, analysed));
    }
    out
}

#[cfg(test)]
mod tests;
