//! Scoring decoded audio against its source with a noise-to-mask ratio (NMR) and a
//! signal-to-noise ratio (SNR), for tuning and checking Pieria's audio encoders
//! (`docs/decisions/nmr.md`).
//!
//! Both inputs are raw interleaved 32-bit float samples, little-endian. The copy may lag the
//! reference by a number of samples per channel ([`Audio::delay`]), such as an encoder's
//! priming samples left in by its decoder; the samples compared are the reference's from the
//! start and the copy's from the delay on, as many as both hold.
//!
//! The SNR is the reference's energy over the energy of the difference, over every sample
//! compared. The NMR is taken in frames of 512 samples every 256 ([`model`] says how each
//! frame's bands and masks are found): a frame of one channel scores the mean of its 26 bands'
//! noise-to-mask ratios, in dB, and the NMR is the mean of those scores over every frame of
//! every channel where the reference isn't silent. Frames start every 256 samples while a whole
//! frame and at least one sample more remain.

mod job;
mod model;

use pieria_core::pipeline;
use pieria_core::{Error, Limits, Source, Threads};

use job::{Job, Part, Worker};
pub use model::{BAND_COUNT, BANDS, LARGEST};
use model::{HOP, Model};

/// Samples per channel each job covers: 64 frames' starts.
const BLOCK: usize = 64 * HOP;

/// Bytes a worker holds per channel: a block and the frame that reaches past it, as raw
/// samples (4 bytes each) and as both inputs' 64-bit floats (8 bytes each).
const WORKER_BYTES: u64 = ((BLOCK + HOP) * (4 + 8 + 8)) as u64;

/// How the two inputs' samples are laid out and lined up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Audio {
    channels: usize,
    rate: u32,
    delay: u64,
}

impl Audio {
    /// `channels` interleaved channels at `rate` Hz, the copy lagging the reference by `delay`
    /// samples per channel; refused if there is no channel, if the rate is below 40 kHz (the
    /// last band starts at 20 kHz), or if one worker's memory (20 bytes per sample of each
    /// channel in a block of 16,640) would go past `limits`.
    pub fn new(channels: u16, rate: u32, delay: u64, limits: &Limits) -> Result<Self, Error> {
        if channels == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "audio with no channel",
            });
        }
        if rate < model::MIN_RATE {
            return Err(Error::Unsupported {
                at: 0,
                what: "a sample rate below 40 kHz",
            });
        }
        limits.allocation(WORKER_BYTES * u64::from(channels), 0)?;
        Ok(Self {
            channels: usize::from(channels),
            rate,
            delay,
        })
    }

    /// Channels.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Samples per second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Samples per channel the copy lags the reference by.
    pub fn delay(&self) -> u64 {
        self.delay
    }

    /// Bytes per sample of every channel.
    fn width(&self) -> u64 {
        4 * self.channels as u64
    }
}

/// The scores of a copy against its reference.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Noise {
    /// The signal-to-noise ratio, in dB.
    pub snr: f64,
    /// The mean noise-to-mask ratio of the frames counted, in dB: −∞ if the copy is exact in
    /// any of them (a frame's ratio is then −∞), and not a number if no frame was counted.
    pub nmr: f64,
    /// The percentage of frames counted whose noise-to-mask ratio is above 0 dB, not a number
    /// if no frame was counted.
    pub bad: f64,
    /// Frames counted, each channel's separately: those where the reference isn't silent.
    pub frames: usize,
    /// Each band's mean noise-to-mask ratio over the frames counted, in dB, the bands starting
    /// at [`BANDS`]; `None` for a band no bin of the transform falls in at this rate (only
    /// from 64,512 Hz up, such as the bands from 200, 400 and 770 Hz at 96 kHz), which has no
    /// ratio to give.
    pub bands: [Option<f64>; BAND_COUNT],
}

/// Scores `copy` against `reference`, both raw samples laid out as `audio` says, on up to
/// `threads` threads: as many as `limits` hold workers for, all workers' memory together
/// counted as one allocation. Each worker takes whole blocks of samples, and their sums are
/// added in order, so every count gives the same numbers.
///
/// Refused before anything is scored: inputs of unknown length, ending in part of a sample,
/// or with no sample to compare once the copy's delay is skipped. A sample that isn't a
/// number within ±[`LARGEST`] is refused where it is found.
pub fn noise<S: Source + Sync + ?Sized>(
    reference: &S,
    copy: &S,
    audio: &Audio,
    limits: &Limits,
    threads: Threads,
) -> Result<Noise, Error> {
    let length = compared(reference, copy, audio)?;
    let threads = workers(audio, limits, threads)?;
    let blocks = length.div_ceil(BLOCK as u64);
    let model = Model::new(audio.rate);
    let has_bins = model.has_bins();
    let job = Job {
        inputs: [reference, copy],
        audio: *audio,
        length,
        model,
    };
    if threads.get() > 1 && blocks > 1 {
        let ran = pipeline::ordered(
            threads,
            |feed| {
                for i in 0..blocks {
                    if !feed.send(i) {
                        break;
                    }
                }
                Ok(())
            },
            || Worker::new(audio),
            |worker, i| job.block(worker, i),
            |results| {
                // Each block's sums are added as they come, in order, and not kept.
                let mut all = Part::default();
                for part in results {
                    all.add(&part??);
                }
                Ok(all)
            },
        );
        // Only threads that couldn't start fail the pipeline itself; then one thread does it.
        if let Ok(done) = ran {
            return done.map(|all| all.scores(&has_bins));
        }
    }
    let mut worker = Worker::new(audio);
    let mut all = Part::default();
    for i in 0..blocks {
        all.add(&job.block(&mut worker, i)?);
    }
    Ok(all.scores(&has_bins))
}

/// How many workers to run: at most `threads`, and no more than `limits` hold when every
/// worker's memory is counted together as one allocation.
fn workers(audio: &Audio, limits: &Limits, threads: Threads) -> Result<Threads, Error> {
    let each = WORKER_BYTES * audio.channels as u64;
    limits.allocation(each, 0)?;
    let fit = usize::try_from(limits.max_allocation / each).unwrap_or(usize::MAX);
    Ok(Threads::new(threads.get().min(fit)))
}

/// How many samples per channel are compared, once each input is found to hold whole samples.
fn compared<S: Source + ?Sized>(reference: &S, copy: &S, audio: &Audio) -> Result<u64, Error> {
    let (Some(a), Some(b)) = (reference.size(), copy.size()) else {
        return Err(Error::Unsupported {
            at: 0,
            what: "an input of unknown length",
        });
    };
    let width = audio.width();
    for size in [a, b] {
        if size % width != 0 {
            return Err(Error::Invalid {
                at: size - size % width,
                what: "not a whole number of samples",
            });
        }
    }
    let length = (a / width).min((b / width).saturating_sub(audio.delay));
    if length == 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "no sample to compare",
        });
    }
    Ok(length)
}

#[cfg(test)]
mod tests;
