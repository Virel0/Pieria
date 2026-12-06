//! Encoding MP3 (MPEG-1, 2 and 2.5 Layer III), written from the decoder's observations: the
//! syntax `docs/observations/mp3-layout.md` records and the tables the decoder measured, run
//! backwards. The psychoacoustic model, the block switching, the bit allocation and the rate
//! control are this encoder's own (`docs/decisions/mp3-encoder.md`).
//!
//! An [`Encoder`] takes planar `f32` blocks of any length, full scale at 1, mono or left then
//! right, and hands out each frame as the bit reservoir lets go of it: the frames, one after
//! another, are a raw `.mp3` stream. The decoded stream runs [`DELAY`] samples behind the input
//! through a decoder that trims nothing (ffmpeg's and AudioToolbox's trim [`DECODER_DELAY`] of
//! them themselves); [`Encoder::finish`] pads the end with silence until every sample given has
//! come out, and gives what an Info frame needs to trim the stream back to the input.
//!
//! [`DECODER_DELAY`]: crate::DECODER_DELAY

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};

mod analysis;
mod codes;
mod frame;
mod granule;
pub mod info;
mod layout;
mod packer;
mod parallel;
mod psycho;
mod quantize;
mod scalefac;
mod settings;
mod syntax;
mod transform;
mod transient;
mod writer;

pub use settings::{Rate, Settings, Stereo};

use analysis::Analysed;
use frame::{Output, Planner, Prepared, prepare, quantize};
use transform::{HISTORY, Slots, analyse};
use transient::{AFTER, BEFORE, attack, block_type};

/// Samples the decoded stream runs behind the input, through the analysis filter bank, the
/// transform's overlap and the synthesis: 1056, measured through the decoder in the tests.
pub const DELAY: usize = transform::DELAY;

/// Samples kept before a batch's first frame: the block types read attacks two granules back.
const KEEP: usize = 2 * 576 + BEFORE;

/// Samples needed after a batch's last frame before it is coded: the attacks two granules on.
const AHEAD: usize = 576 + AFTER;

/// Frames coded together, on however many threads: the bits each is given are planned from the
/// reservoir its batch starts with, so a batch of the same size on any number of threads makes
/// the same bytes. About 0.4 s at 44.1 kHz.
const BATCH: usize = 16;

/// What a finished stream holds, for its Info frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    /// Frames written.
    pub frames: u64,
    /// Samples per channel given.
    pub samples: u64,
}

/// Encodes audio to MP3 frames, a block at a time.
#[derive(Debug)]
pub struct Encoder {
    settings: Settings,
    threads: usize,
    planner: Planner,
    output: Output,
    /// Each channel's samples, from `KEEP` before the next batch's first frame on.
    pcm: Vec<Vec<f32>>,
    /// Samples per channel given so far.
    given: u64,
    /// Where the next batch's searches start: the last batch's last frame's offset.
    hint: i32,
}

impl Encoder {
    /// An encoder for the stream `settings` describe, on the calling thread. Its memory, about
    /// a megabyte, is checked against `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        Self::with_threads(settings, limits, Threads::ONE)
    }

    /// An encoder that codes the frames of a batch on `threads` threads at once, with the same
    /// bytes as on one (`docs/decisions/threads.md`). Its memory, about a megabyte, is checked
    /// against `limits`.
    pub fn with_threads(
        settings: Settings,
        limits: &Limits,
        threads: Threads,
    ) -> Result<Self, Error> {
        settings.check()?;
        let channels = usize::from(settings.channels);
        let samples = KEEP + BATCH * settings.frame_samples() + AHEAD;
        // The samples held, and a batch's analysis: about 40 KB a frame.
        let bytes = 4 * channels * samples + 40 * 1024 * BATCH;
        limits.allocation(bytes as u64, 0)?;
        let mut pcm = vec![Vec::with_capacity(samples); channels];
        for p in &mut pcm {
            p.resize(KEEP, 0.0);
        }
        Ok(Self {
            settings,
            threads: threads.get(),
            planner: Planner::new(settings),
            output: Output::new(settings),
            pcm,
            given: 0,
            hint: 0,
        })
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
        if block.samples.len() < channels * block.len {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block with fewer samples than it says",
            });
        }
        let full = KEEP + BATCH * self.settings.frame_samples() + AHEAD;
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
        let step = self.settings.frame_samples();
        let needed = (self.given + DELAY as u64).div_ceil(step as u64);
        while self.output.frames() < needed {
            let frames = (needed - self.output.frames()).min(BATCH as u64) as usize;
            for pcm in &mut self.pcm {
                pcm.resize(KEEP + BATCH * step + AHEAD, 0.0);
            }
            self.batch(frames, &mut each)?;
        }
        self.output.finish(&mut each)?;
        Ok(Summary {
            frames: self.output.frames(),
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
        let granules = frames * s.granules();
        let pcm: Vec<&[f32]> = self.pcm.iter().map(Vec::as_slice).collect();
        // Attacks in any channel, from two granules before the batch to two after.
        let wanted: Vec<bool> = (0..granules + 4)
            .map(|i| pcm.iter().any(|p| attack(p, KEEP + 576 * i - 2 * 576)))
            .collect();
        let types: Vec<u8> = wanted
            .windows(5)
            .map(|w| block_type(&std::array::from_fn(|i| w.get(i).copied().unwrap_or(false))))
            .collect();
        let prepared: Vec<Prepared> = parallel::runs(frames, self.threads, |run| {
            analyse_run(&s, &pcm, &types, run)
        });
        let entropy: Vec<f32> = prepared.iter().map(|p| p.entropy).collect();
        let budgets = self.planner.plan(&entropy, self.output.available());
        let hint = self.hint;
        let coded = parallel::runs(frames, self.threads, |run| {
            run.filter_map(|f| Some(quantize(&s, prepared.get(f)?, *budgets.get(f)?, hint)))
                .collect()
        });
        self.hint = coded.last().map_or(hint, |f| f.offset);
        for frame in &coded {
            self.output.write(frame, each)?;
        }
        let used = frames * s.frame_samples();
        for p in &mut self.pcm {
            p.drain(..used);
        }
        Ok(())
    }
}

/// Analyses and prepares the batch's frames `run`, from the samples held (`pcm`, the batch's
/// first new sample at `KEEP`) and each granule's block type.
fn analyse_run(
    s: &Settings,
    pcm: &[&[f32]],
    types: &[u8],
    run: std::ops::Range<usize>,
) -> Vec<Prepared> {
    let channels = usize::from(s.channels);
    let model = psycho::model(s.rate_table());
    let slots_of = |c: usize, g: usize| -> Slots {
        // Granule g - 1 of the batch (g counts from one before the batch).
        let mut out: Slots = [[0.0; 32]; 18];
        let start = KEEP + 576 * g - 576 - HISTORY;
        let span = pcm
            .get(c)
            .and_then(|p| p.get(start..start + HISTORY + 576))
            .unwrap_or_default();
        analyse(span, &mut out);
        out
    };
    // The bandwidth as a share of the Nyquist frequency.
    let band = s.bandwidth() / (f64::from(s.sample_rate) / 2.0);
    let first = run.start * s.granules();
    let mut before: Vec<Slots> = (0..channels).map(|c| slots_of(c, first)).collect();
    let mut out = Vec::with_capacity(run.len());
    for f in run {
        let mut granules = Vec::with_capacity(s.granules());
        for gr in 0..s.granules() {
            let g = f * s.granules() + gr;
            let kind = types.get(g).copied().unwrap_or(0);
            let mut pair = [Analysed::empty(), Analysed::empty()];
            for (c, (slot, b)) in pair.iter_mut().zip(before.iter_mut()).enumerate() {
                let now = slots_of(c, g + 1);
                *slot = Analysed::new(model, s.rate_table(), b, &now, kind, band);
                *b = now;
            }
            granules.push(pair);
        }
        out.push(prepare(s, granules));
    }
    out
}

#[cfg(test)]
mod tests;
