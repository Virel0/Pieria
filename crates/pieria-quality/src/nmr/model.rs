//! One frame of one channel: its spectrum and its noise's in 26 bands, the mask each band's
//! signal sets, and the noise-to-mask ratio of each band.
//!
//! A frame is 512 samples under a Hann window (the symmetric one, 0.5 − 0.5·cos(2πn/511)),
//! taken through a 512-point FFT; bin k is at k·rate/512 Hz, and bins 0 to 256 are kept. A
//! band holds the bins from its lower edge up to the next band's, the last one up to half the
//! rate plus 1 Hz. Its mask is the signal's energy in every band spread to it, 25 dB less per
//! band from below and 15 dB less per band from above, then 12 dB less; but at least the
//! threshold in quiet at the band's quietest bin (Terhardt's formula, with the energy of a
//! full-scale 1 kHz sine taken as 96 dB SPL). A band no bin falls in has the highest floor
//! (200 dB) and no noise, so its ratio is 0, and it counts towards a frame's mean as 0; its own
//! mean has no value. That happens only at rates of 64,512 Hz or more (bins 126 Hz or more
//! apart): at 88.2 kHz to the bands from 200 and 400 Hz, at 96 kHz to those and the one from
//! 770 Hz, at 192 kHz to the ones from 100, 200, 400, 510, 770, 920 and 1270 Hz.
//!
//! The transform runs in 32-bit floats, so samples are kept within ±[`LARGEST`]: a frame's
//! error is then at most twice that, and its transform at most 512 times more, about 1e33, far
//! inside a 32-bit float's range of 3.4e38. With every ratio finite (each mask is at least its
//! band's floor, which isn't 0), a frame's score is finite or −∞, never not a number.

use std::f64::consts::PI;

use pieria_vorbis::Fft;

/// Samples in a frame.
pub(crate) const SIZE: usize = 512;
/// Samples from one frame's start to the next's.
pub(crate) const HOP: usize = 256;
/// Bins of the transform kept: 0 to half the frame.
const BINS: usize = SIZE / 2 + 1;

/// How many bands there are.
pub const BAND_COUNT: usize = 26;

/// Each band's lower edge, in Hz: bands of about a third of an octave from 100 Hz to 20 kHz,
/// and one below 100 Hz.
pub const BANDS: [u32; BAND_COUNT] = [
    0, 100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150,
    3700, 4400, 5300, 6400, 7700, 9500, 12000, 15500, 20000,
];

/// The largest magnitude a sample may have: far beyond any audio level, and small enough that
/// the 32-bit transform can't overflow.
pub const LARGEST: f32 = 1e30;

/// The lowest sample rate the bands fit in: the last band starts at 20 kHz.
pub(crate) const MIN_RATE: u32 = 40_000;

/// The silence test: a frame of the reference whose energy (the sum over its bins) is below
/// this, per sample, isn't counted.
const SILENT: f64 = 1e-7;

/// How far below the spread energy the mask is: 12 dB.
const OFFSET_DB: f64 = -12.0;

/// One band's noise against its mask, for each band.
pub(crate) type Ratios = [f64; BAND_COUNT];

/// What every frame at one sample rate shares.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    window: [f64; SIZE],
    /// Where each sample goes in the FFT's input: its index with its 9 bits reversed.
    order: [usize; SIZE],
    /// Each bin's band.
    band: [usize; BINS],
    /// How much of band j's energy reaches band i's mask, at `spread[i][j]`.
    spread: [[f64; BAND_COUNT]; BAND_COUNT],
    /// Each band's least mask: its threshold in quiet.
    floor: [f64; BAND_COUNT],
    fft: Fft,
}

/// One worker's memory for the transform.
#[derive(Debug, Clone)]
pub(crate) struct Work {
    windowed: [f64; SIZE],
    re: [f32; SIZE],
    im: [f32; SIZE],
}

impl Default for Work {
    fn default() -> Self {
        Self {
            windowed: [0.0; SIZE],
            re: [0.0; SIZE],
            im: [0.0; SIZE],
        }
    }
}

impl Model {
    /// The model at `rate` Hz, at least [`MIN_RATE`].
    pub(crate) fn new(rate: u32) -> Self {
        let fs = f64::from(rate);
        let window = std::array::from_fn(|i| {
            // NumPy's `hanning`, term for term: 0.5 + 0.5·cos(πn/511) for n = −511, −509, … 511.
            let n = (2 * i) as f64 - (SIZE - 1) as f64;
            0.5 + 0.5 * (PI * n / (SIZE - 1) as f64).cos()
        });
        let order = std::array::from_fn(|i| ((i as u32).reverse_bits() >> (32 - 9)) as usize);
        // Bin k's frequency as k times 1 / (512 · (1 / rate)), which puts a bin that falls on a
        // band's edge (12 kHz at 48 kHz) on the same side as NumPy's `rfftfreq` does.
        let step = 1.0 / (SIZE as f64 * (1.0 / fs));
        let freq: [f64; BINS] = std::array::from_fn(|k| k as f64 * step);
        let top = fs / 2.0 + 1.0;
        let band = freq.map(|f| {
            BANDS
                .iter()
                .rposition(|&edge| f64::from(edge) <= f && f < top)
                .unwrap_or(0)
        });
        let spread = std::array::from_fn(|i| {
            std::array::from_fn(|j| match j.cmp(&i) {
                std::cmp::Ordering::Less => 10f64.powf(-25.0 * (i - j) as f64 / 10.0),
                std::cmp::Ordering::Greater => 10f64.powf(-15.0 * (j - i) as f64 / 10.0),
                std::cmp::Ordering::Equal => 1.0,
            })
        });
        let mut model = Self {
            window,
            order,
            band,
            spread,
            floor: [0.0; BAND_COUNT],
            fft: Fft::new(SIZE),
        };
        model.floor = model.floors(fs, &freq);
        model
    }

    /// Whether each band holds at least one bin.
    pub(crate) fn has_bins(&self) -> [bool; BAND_COUNT] {
        std::array::from_fn(|b| self.band.contains(&b))
    }

    /// Each band's threshold in quiet, as energy in the transform's scale.
    fn floors(&self, fs: f64, freq: &[f64; BINS]) -> [f64; BAND_COUNT] {
        let mut work = Work::default();
        let sine = (0..SIZE).map(|n| (2.0 * PI * 1000.0 * n as f64 / fs).sin());
        let full: f64 = self.power(sine, &mut work).iter().sum();
        let mut quietest = [f64::INFINITY; BAND_COUNT];
        for (&f, &b) in freq.iter().zip(&self.band) {
            let k = (f.max(20.0) / 1000.0).min(20.0);
            let db =
                3.64 * k.powf(-0.8) - 6.5 * (-0.6 * (k - 3.3) * (k - 3.3)).exp() + 1e-3 * k.powi(4);
            if let Some(q) = quietest.get_mut(b) {
                *q = q.min(db);
            }
        }
        quietest.map(|db| full * 10f64.powf((db.min(200.0) - 96.0) / 10.0))
    }

    /// The energy in each kept bin of `samples` (the frame's 512, in order) windowed.
    fn power(&self, samples: impl Iterator<Item = f64>, work: &mut Work) -> [f64; BINS] {
        for ((w, x), &h) in work.windowed.iter_mut().zip(samples).zip(&self.window) {
            *w = x * h;
        }
        for ((re, im), &from) in work.re.iter_mut().zip(&mut work.im).zip(&self.order) {
            *re = work.windowed.get(from).copied().unwrap_or(0.0) as f32;
            *im = 0.0;
        }
        // The FFT runs the other way round, e^(+2πi nk/512); for real input that gives each
        // bin's conjugate, of the same energy.
        self.fft.run(&mut work.re, &mut work.im);
        let mut power = [0.0; BINS];
        for ((p, &re), &im) in power.iter_mut().zip(&work.re).zip(&work.im) {
            let (re, im) = (f64::from(re), f64::from(im));
            *p = re * re + im * im;
        }
        power
    }

    /// The sum of `power` over each band's bins.
    fn bands(&self, power: &[f64; BINS]) -> [f64; BAND_COUNT] {
        let mut sums = [0.0; BAND_COUNT];
        for (&p, &b) in power.iter().zip(&self.band) {
            if let Some(s) = sums.get_mut(b) {
                *s += p;
            }
        }
        sums
    }

    /// Each band's noise-to-mask ratio for one frame of one channel, `reference` and `copy`
    /// its 512 samples from each input; `None` if the reference is silent there.
    pub(crate) fn frame(
        &self,
        reference: impl Iterator<Item = f64> + Clone,
        copy: impl Iterator<Item = f64>,
        work: &mut Work,
    ) -> Option<Ratios> {
        let signal = self.bands(&self.power(reference.clone(), work));
        if signal.iter().sum::<f64>() < SILENT * SIZE as f64 {
            return None;
        }
        let errors = copy.zip(reference).map(|(o, r)| o - r);
        let noise = self.bands(&self.power(errors, work));
        let scale = 10f64.powf(OFFSET_DB / 10.0);
        let mut ratios = [0.0; BAND_COUNT];
        for (((ratio, row), &n), &floor) in ratios
            .iter_mut()
            .zip(&self.spread)
            .zip(&noise)
            .zip(&self.floor)
        {
            let spread: f64 = row.iter().zip(&signal).map(|(s, e)| s * e).sum();
            *ratio = n / (spread * scale).max(floor);
        }
        Some(ratios)
    }
}

#[cfg(test)]
mod tests;
