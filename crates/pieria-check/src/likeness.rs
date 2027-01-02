//! Whether two tracks hold the same sound, whatever they are stored as: their passages are laid
//! over one another where they fit best, then compared bit by bit, since a dub differs from the
//! original only while somebody speaks. `docs/decisions/check-source.md` says what the numbers
//! rest on.

use std::ops::Range;

use crate::spectrum::{Bins, Transform};

/// The rate passages are compared at. Speech lies below, and so does what lossy codecs keep as
/// it was: what they make up again at the other end lies above.
pub(crate) const RATE: u32 = 8000;

/// How far apart two tracks may lie, in samples: a second.
const APART: usize = RATE as usize;

/// The transform's size: a passage and the distance either way.
const POINTS: usize = 65_536;

/// The longest passage that fits it.
pub(crate) const LONGEST: usize = POINTS - APART;

/// A bit's length: two fifths of a second, about a word.
const BIT: usize = RATE as usize * 2 / 5;

/// How far below its passage's mean power a bit may lie in both tracks and still be compared.
const ACTIVE: f64 = 0.003;

/// The power below which a whole passage counts as silent here: −70 dB.
const SILENT: f64 = 1e-7;

/// How far the best fit of one bit may lie from the passage's, in samples.
const WANDER: usize = 2;

/// How many samples to each side a fit between two samples is worked out from.
const REACH: usize = 8;

/// How close to a hole samples aren't compared: a codec's frames overlap, and so does the filter.
const NEAR: usize = RATE as usize / 20;

/// A passage of one track, ready to be compared.
pub(crate) struct Voice {
    samples: Vec<f32>,
    bins: Bins,
    /// The samples no sound came for, and those close by.
    holes: Vec<Range<usize>>,
}

/// Compares passages.
pub(crate) struct Comparer {
    transform: Transform,
    filter: Vec<f32>,
}

/// How two passages compare.
pub(crate) struct Fit {
    /// How well each bit of the passage fits, from 0 to 1; only those that hold sound.
    pub bits: Vec<f32>,
    /// How much later the first track's sound comes than the second's, in samples.
    pub later: i64,
}

impl Comparer {
    pub(crate) fn new() -> Self {
        Self {
            transform: Transform::new(POINTS),
            filter: filter(),
        }
    }

    /// A passage that sound came for throughout.
    #[cfg(test)]
    pub(crate) fn voice(&self, samples: &[f32]) -> Voice {
        self.voice_but_for(samples, &[])
    }

    /// Makes a passage at [`RATE`] ready: only what lies between 300 and 3,400 Hz, its treble
    /// raised so that a deep note doesn't outweigh a voice. No sound came for the `holes`, in ms: nothing there is compared.
    pub(crate) fn voice_but_for(&self, samples: &[f32], holes: &[Range<usize>]) -> Voice {
        let samples = samples.get(..LONGEST).unwrap_or(samples);
        let half = self.filter.len() / 2;
        let at = |i: usize| -> f32 {
            self.filter
                .iter()
                .enumerate()
                .filter_map(|(k, w)| Some(w * samples.get((i + half).checked_sub(k)?)?))
                .sum()
        };
        let samples: Vec<f32> = (0..samples.len()).map(at).collect();
        let bins = self.transform.real(&samples);
        let at = |ms: usize| ms * RATE as usize / 1000;
        let holes = holes
            .iter()
            .map(|h| at(h.start).saturating_sub(NEAR)..at(h.end) + NEAR)
            .collect();
        Voice {
            samples,
            bins,
            holes,
        }
    }

    /// Compares two passages taken at the same time of the file.
    pub(crate) fn compare(&self, a: &Voice, b: &Voice) -> Fit {
        let fits = self.transform.correlate(&a.bins, &b.bins, APART);
        let best = (0..fits.len())
            .max_by(|&i, &j| {
                let size = |i: usize| fits.get(i).map_or(0.0, |f| f.abs());
                // The nearest of equals, as silence gives.
                let near = |i: usize| std::cmp::Reverse(i.abs_diff(APART));
                size(i).total_cmp(&size(j)).then(near(i).cmp(&near(j)))
            })
            .unwrap_or(APART);
        let later = best as i64 - APART as i64;
        let mean = |v: &Voice| power(&v.samples) / v.samples.len().max(1) as f64;
        let (loud_a, loud_b) = (mean(a), mean(b));
        let mut bits = Vec::new();
        let margin = WANDER + REACH;
        for start in (0..a.samples.len()).step_by(BIT) {
            let Some(bit) = a.samples.get(start..start + BIT) else {
                break;
            };
            // The bit of `b` that lies under it, and as much to each side as fits are tried for.
            let from = (start as i64 - later - margin as i64).try_into().ok();
            let Some((from, other)) = from.and_then(|from: usize| {
                let other = b.samples.get(from..from + BIT + 2 * margin)?;
                Some((from, other))
            }) else {
                continue;
            };
            if a.missing(start..start + BIT) || b.missing(from..from + other.len()) {
                continue;
            }
            let under = other.get(margin..margin + BIT).unwrap_or_default();
            let active =
                |bit: &[f32], loud: f64| loud > SILENT && power(bit) / BIT as f64 > loud * ACTIVE;
            if active(bit, loud_a) || active(under, loud_b) {
                bits.push(fit(bit, other));
            }
        }
        Fit { bits, later }
    }
}

impl Voice {
    /// Whether some of `part` didn't come.
    fn missing(&self, part: Range<usize>) -> bool {
        let meets = |h: &Range<usize>| h.start < part.end && part.start < h.end;
        self.holes.iter().any(meets)
    }
}

fn power(samples: &[f32]) -> f64 {
    samples.iter().map(|&s| f64::from(s).powi(2)).sum()
}

/// How well `bit` fits into `other`, which reaches [`WANDER`] and [`REACH`] further to each side:
/// the greatest of their normalized correlations over the distances between, whole samples and
/// quarters.
fn fit(bit: &[f32], other: &[f32]) -> f32 {
    let margin = WANDER + REACH;
    let raw: Vec<f64> = (0..=2 * margin)
        .map(|lag| {
            let under = other.get(lag..).unwrap_or_default();
            bit.iter()
                .zip(under)
                .map(|(&x, &y)| f64::from(x) * f64::from(y))
                .sum()
        })
        .collect();
    let under = power(other.get(margin..margin + bit.len()).unwrap_or_default());
    let scale = (power(bit) * under).sqrt();
    if scale <= 0.0 {
        return 0.0;
    }
    let between = |quarters: i64| -> f64 {
        let at = margin as f64 + quarters as f64 / 4.0;
        raw.iter()
            .enumerate()
            .map(|(k, v)| {
                let x = at - k as f64;
                let reach = REACH as f64 + 1.0;
                if x.abs() >= reach {
                    return 0.0;
                }
                let window = (std::f64::consts::FRAC_PI_2 * x / reach).cos().powi(2);
                v * sinc(x) * window
            })
            .sum()
    };
    let most = 4 * WANDER as i64;
    let best = (-most..=most).map(|q| between(q).abs()).fold(0.0, f64::max);
    (best / scale).min(1.0) as f32
}

fn sinc(x: f64) -> f64 {
    let x = x * std::f64::consts::PI;
    if x.abs() < 1e-9 { 1.0 } else { x.sin() / x }
}

/// The filter of [`Comparer::voice`]: a windowed-sinc band-pass of 129 taps, then
/// x(n) − 0.9 x(n − 1).
fn filter() -> Vec<f32> {
    let half = 64.0;
    let (low, high) = (300.0 / f64::from(RATE), 3400.0 / f64::from(RATE));
    let band: Vec<f64> = (0..129)
        .map(|k| {
            let x = f64::from(k) - half;
            let window = (std::f64::consts::FRAC_PI_2 * x / (half + 1.0))
                .cos()
                .powi(2);
            let pass = |edge: f64| 2.0 * edge * sinc(2.0 * edge * x);
            (pass(high) - pass(low)) * window
        })
        .collect();
    let at = |k: usize| band.get(k).copied().unwrap_or(0.0);
    (0..=band.len())
        .map(|k| (at(k) - 0.9 * k.checked_sub(1).map_or(0.0, at)) as f32)
        .collect()
}

#[cfg(test)]
mod tests;
