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

mod model;

use pieria_core::pipeline;
use pieria_core::{Error, Limits, Source, Threads, read_exact_at};

pub use model::{BAND_COUNT, BANDS};
use model::{HOP, Model, Ratios, SIZE, Work};

/// Samples per channel each job covers: 64 frames' starts.
const BLOCK: usize = 64 * HOP;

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
    /// last band starts at 20 kHz), or if the memory a job takes would go past `limits`.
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
        // Each job holds its samples as 64-bit floats.
        limits.allocation(((BLOCK + HOP) * 8) as u64 * u64::from(channels), 0)?;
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
    /// The percentage of frames counted whose noise-to-mask ratio is above 0 dB.
    pub bad: f64,
    /// Frames counted, each channel's separately: those where the reference isn't silent.
    pub frames: usize,
    /// Each band's mean noise-to-mask ratio over the frames counted, in dB, the bands starting
    /// at [`BANDS`].
    pub bands: [f64; BAND_COUNT],
}

/// Scores `copy` against `reference`, both raw samples laid out as `audio` says, on `threads`
/// threads (each worker takes whole blocks of samples, and their sums are added in order, so
/// every count gives the same numbers).
///
/// Refused before anything is scored: inputs of unknown length, ending in part of a sample,
/// or with no sample to compare once the copy's delay is skipped. A sample that isn't a finite
/// number is refused where it is found.
pub fn noise<S: Source + Sync + ?Sized>(
    reference: &S,
    copy: &S,
    audio: &Audio,
    limits: &Limits,
    threads: Threads,
) -> Result<Noise, Error> {
    let length = compared(reference, copy, audio)?;
    let blocks = limits.elements(length.div_ceil(BLOCK as u64), 0)?;
    let job = Job {
        inputs: [reference, copy],
        audio: *audio,
        length,
        model: Model::new(audio.rate),
    };
    let mut parts = Vec::with_capacity(blocks);
    let mut threaded = false;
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
            Worker::default,
            |worker, i| job.block(worker, i),
            |results| {
                results
                    .map(|r| r.and_then(|r| r))
                    .collect::<Result<Vec<_>, _>>()
            },
        );
        // Only threads that couldn't start fail the pipeline itself; then one thread does it.
        if let Ok(done) = ran {
            parts = done?;
            threaded = true;
        }
    }
    if !threaded {
        let mut worker = Worker::default();
        for i in 0..blocks {
            parts.push(job.block(&mut worker, i)?);
        }
    }
    Ok(total(&parts))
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

/// What every worker shares.
struct Job<'a, S: ?Sized> {
    inputs: [&'a S; 2],
    audio: Audio,
    /// Samples per channel compared.
    length: u64,
    model: Model,
}

/// One worker's memory: a block's bytes, its samples from each input, and the transform's.
#[derive(Default)]
struct Worker {
    bytes: Vec<u8>,
    samples: [Vec<f64>; 2],
    work: Work,
}

/// One block's sums.
#[derive(Debug, Clone, Copy, Default)]
struct Part {
    signal: f64,
    noise: f64,
    /// The sum of the frames' scores in dB, how many are above 0 dB, and how many there are.
    nmr: f64,
    bad: usize,
    frames: usize,
    /// The sum of each band's ratio over the frames.
    bands: Ratios,
}

/// How an input is named in an error about one of its samples.
const NOT_FINITE: [&str; 2] = [
    "a sample that isn't a finite number, in the reference",
    "a sample that isn't a finite number, in the copy scored",
];

impl<S: Source + ?Sized> Job<'_, S> {
    /// Block `i`'s sums: the SNR's over its samples, the NMR's over the frames starting in it.
    fn block(&self, worker: &mut Worker, i: usize) -> Result<Part, Error> {
        let channels = self.audio.channels;
        let start = (i * BLOCK) as u64;
        let end = (start + BLOCK as u64).min(self.length);
        // A frame starting in the block reaches at most 256 samples past it.
        let read = (end + HOP as u64).min(self.length) - start;
        let skips = [0, self.audio.delay];
        let width = self.audio.width();
        for (((input, samples), skip), what) in self
            .inputs
            .iter()
            .zip(&mut worker.samples)
            .zip(skips)
            .zip(NOT_FINITE)
        {
            let at = (start + skip) * width;
            worker.bytes.resize((read * width) as usize, 0);
            read_exact_at(*input, at, &mut worker.bytes)?;
            samples.clear();
            for (j, word) in worker.bytes.as_chunks::<4>().0.iter().enumerate() {
                let v = f32::from_le_bytes(*word);
                if !v.is_finite() {
                    return Err(Error::Invalid {
                        at: at + 4 * j as u64,
                        what,
                    });
                }
                samples.push(f64::from(v));
            }
        }
        let [reference, copy] = &worker.samples;
        let mut part = Part::default();
        let own = (end - start) as usize * channels;
        for (&r, &o) in reference.iter().zip(copy).take(own) {
            part.signal += r * r;
            part.noise += (o - r) * (o - r);
        }
        let mut s = start;
        while s < end && s + (SIZE as u64) < self.length {
            let first = (s - start) as usize * channels;
            for c in 0..channels {
                let r = reference
                    .iter()
                    .skip(first + c)
                    .step_by(channels)
                    .take(SIZE);
                let o = copy.iter().skip(first + c).step_by(channels).take(SIZE);
                let ratios = self.model.frame(r.copied(), o.copied(), &mut worker.work);
                if let Some(ratios) = ratios {
                    add(&mut part, &ratios);
                }
            }
            s += HOP as u64;
        }
        Ok(part)
    }
}

/// Counts one frame's ratios into `part`.
fn add(part: &mut Part, ratios: &Ratios) {
    let mean = ratios.iter().sum::<f64>() / BAND_COUNT as f64;
    let db = 10.0 * mean.log10();
    part.nmr += db;
    part.bad += usize::from(db > 0.0);
    part.frames += 1;
    for (sum, r) in part.bands.iter_mut().zip(ratios) {
        *sum += r;
    }
}

/// The scores from every block's sums, added in order.
fn total(parts: &[Part]) -> Noise {
    let mut all = Part::default();
    for p in parts {
        all.signal += p.signal;
        all.noise += p.noise;
        all.nmr += p.nmr;
        all.bad += p.bad;
        all.frames += p.frames;
        for (sum, b) in all.bands.iter_mut().zip(&p.bands) {
            *sum += b;
        }
    }
    let frames = all.frames as f64;
    Noise {
        snr: 10.0 * (all.signal / all.noise.max(1e-30)).log10(),
        nmr: all.nmr / frames,
        bad: 100.0 * all.bad as f64 / frames,
        frames: all.frames,
        bands: all.bands.map(|sum| 10.0 * (sum / frames).log10()),
    }
}

#[cfg(test)]
mod tests;
