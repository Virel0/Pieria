//! One block of samples: reading it from both inputs, and its sums for the SNR and the NMR.

use pieria_core::{Error, Source, read_exact_at};

use super::model::{BAND_COUNT, HOP, LARGEST, Model, Ratios, SIZE, Work};
use super::{Audio, BLOCK, Noise};

/// What every worker shares.
pub(super) struct Job<'a, S: ?Sized> {
    pub(super) inputs: [&'a S; 2],
    pub(super) audio: Audio,
    /// Samples per channel compared.
    pub(super) length: u64,
    pub(super) model: Model,
}

/// One worker's memory: a block's bytes, its samples from each input, and the transform's,
/// each allocated once at its full size, so a block never makes them grow.
pub(super) struct Worker {
    bytes: Vec<u8>,
    samples: [Vec<f64>; 2],
    work: Work,
}

impl Worker {
    /// A worker for `audio`'s blocks: `super::WORKER_BYTES` per channel.
    pub(super) fn new(audio: &Audio) -> Self {
        let samples = (BLOCK + HOP) * audio.channels;
        Self {
            bytes: Vec::with_capacity(4 * samples),
            samples: [Vec::with_capacity(samples), Vec::with_capacity(samples)],
            work: Work::default(),
        }
    }
}

/// One block's sums, or every block's so far.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Part {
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
const OUT_OF_RANGE: [&str; 2] = [
    "a sample that isn't a number within ±1e30, in the reference",
    "a sample that isn't a number within ±1e30, in the copy scored",
];

impl<S: Source + ?Sized> Job<'_, S> {
    /// Block `i`'s sums: the SNR's over its samples, the NMR's over the frames starting in it.
    pub(super) fn block(&self, worker: &mut Worker, i: u64) -> Result<Part, Error> {
        let channels = self.audio.channels;
        let start = i * BLOCK as u64;
        let end = (start + BLOCK as u64).min(self.length);
        // A frame starting in the block reaches at most 256 samples past it, so this is at most
        // the block and 256 samples, what the worker's memory holds.
        self.read(worker, start, (end + HOP as u64).min(self.length) - start)?;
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
                let r = reference.iter().skip(first + c).step_by(channels);
                let o = copy.iter().skip(first + c).step_by(channels);
                let ratios = self.model.frame(
                    r.take(SIZE).copied(),
                    o.take(SIZE).copied(),
                    &mut worker.work,
                );
                if let Some(ratios) = ratios {
                    part.frame(&ratios);
                }
            }
            s += HOP as u64;
        }
        Ok(part)
    }

    /// Reads `count` samples per channel from each input, the reference's from `start` and the
    /// copy's from `start` and the delay, into the worker's samples.
    fn read(&self, worker: &mut Worker, start: u64, count: u64) -> Result<(), Error> {
        let skips = [0, self.audio.delay];
        let width = self.audio.width();
        let inputs = self.inputs.iter().zip(&mut worker.samples);
        for (((input, samples), skip), what) in inputs.zip(skips).zip(OUT_OF_RANGE) {
            let at = (start + skip) * width;
            worker.bytes.resize((count * width) as usize, 0);
            read_exact_at(*input, at, &mut worker.bytes)?;
            samples.clear();
            for (j, word) in worker.bytes.as_chunks::<4>().0.iter().enumerate() {
                let v = f32::from_le_bytes(*word);
                if v.is_nan() || v.abs() > LARGEST {
                    return Err(Error::Invalid {
                        at: at + 4 * j as u64,
                        what,
                    });
                }
                samples.push(f64::from(v));
            }
        }
        Ok(())
    }
}

impl Part {
    /// Counts one frame's ratios.
    fn frame(&mut self, ratios: &Ratios) {
        let mean = ratios.iter().sum::<f64>() / BAND_COUNT as f64;
        let db = 10.0 * mean.log10();
        self.nmr += db;
        self.bad += usize::from(db > 0.0);
        self.frames += 1;
        for (sum, r) in self.bands.iter_mut().zip(ratios) {
            *sum += r;
        }
    }

    /// Adds the next block's sums.
    pub(super) fn add(&mut self, next: &Part) {
        self.signal += next.signal;
        self.noise += next.noise;
        self.nmr += next.nmr;
        self.bad += next.bad;
        self.frames += next.frames;
        for (sum, b) in self.bands.iter_mut().zip(&next.bands) {
            *sum += b;
        }
    }

    /// The scores from every block's sums, the bands `has_bins` says are empty left out.
    pub(super) fn scores(&self, has_bins: &[bool; BAND_COUNT]) -> Noise {
        let frames = self.frames as f64;
        let mut bands = [None; BAND_COUNT];
        for ((band, &sum), &has) in bands.iter_mut().zip(&self.bands).zip(has_bins) {
            *band = has.then(|| 10.0 * (sum / frames).log10());
        }
        Noise {
            snr: 10.0 * (self.signal / self.noise.max(1e-30)).log10(),
            nmr: self.nmr / frames,
            bad: 100.0 * self.bad as f64 / frames,
            frames: self.frames,
            bands,
        }
    }
}

#[cfg(test)]
mod tests;
