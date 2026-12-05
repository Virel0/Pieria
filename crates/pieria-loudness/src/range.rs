//! The loudness range (EBU Tech 3342) from short-term loudness taken every 100 ms, as ffmpeg's
//! `ebur128` filter works it out (`docs/observations/loudness-range.md`): each value is kept in a
//! bin 0.01 LU wide, rounded down; values at or below −70 LUFS are dropped, then those more than
//! 20 LU below the power mean of the rest; the range runs from the 10th to the 95th percentile of
//! what is left, each taken as the value at rank ⌈p × (n − 1)⌉ − 1 counted from 0.

/// The lowest loudness kept, in LUFS: Tech 3342's absolute gate.
const FLOOR: f64 = -70.0;
/// Bins per LU.
const PER_LU: f64 = 100.0;
/// Bins from [`FLOOR`] up to +100 LUFS; anything louder, which only float audio far past full
/// scale reaches, goes in the top one.
const BINS: usize = 17_000;
/// The relative gate, in LU below the power mean.
const GATE: f64 = 20.0;

/// Short-term loudness values, counted in bins: a fixed 68 KB however long the audio.
#[derive(Debug, Clone)]
pub(crate) struct ShortTerm {
    bins: Vec<u32>,
    /// The values kept, and their power summed, for the relative gate.
    count: u64,
    power: f64,
}

impl ShortTerm {
    pub(crate) fn new() -> Self {
        Self {
            bins: vec![0; BINS],
            count: 0,
            power: 0.0,
        }
    }

    /// Keeps one short-term loudness value, in LUFS; one at or below the absolute gate, or not a
    /// number, isn't kept.
    pub(crate) fn add(&mut self, lufs: f64) {
        if lufs.is_nan() || lufs <= FLOOR {
            return;
        }
        let bin = bin_of(lufs);
        if let Some(count) = self.bins.get_mut(bin) {
            *count = count.saturating_add(1);
        }
        self.count += 1;
        self.power += 10f64.powf(lufs / 10.0);
    }

    /// Adds another stream's values, as if they had followed these.
    pub(crate) fn merge(&mut self, other: &Self) {
        for (bin, more) in self.bins.iter_mut().zip(&other.bins) {
            *bin = bin.saturating_add(*more);
        }
        self.count += other.count;
        self.power += other.power;
    }

    /// The loudness range in LU, or None when no value passed the gates.
    pub(crate) fn range(&self) -> Option<f64> {
        if self.count == 0 || !self.power.is_finite() {
            return None;
        }
        let mean = 10.0 * (self.power / self.count as f64).log10();
        let gate = bin_of(mean - GATE).min(BINS - 1);
        let kept = self.bins.get(gate..)?;
        let n: u64 = kept.iter().map(|&c| u64::from(c)).sum();
        if n == 0 {
            return None;
        }
        let low = percentile(kept, rank(n, 10))?;
        let high = percentile(kept, rank(n, 95))?;
        Some(high.saturating_sub(low) as f64 / PER_LU)
    }
}

/// The bin a value in LUFS falls in, rounded down, from 0 at [`FLOOR`]; values below it go in
/// bin 0.
fn bin_of(lufs: f64) -> usize {
    let bin = ((lufs - FLOOR) * PER_LU).floor();
    if bin <= 0.0 {
        0
    } else {
        (bin as usize).min(BINS - 1)
    }
}

/// The rank, from 0, of the `percent`th percentile of `n` values: ⌈percent × (n − 1) / 100⌉ − 1,
/// in integers so that 10 % of 370 is exactly 37.
fn rank(n: u64, percent: u64) -> u64 {
    (percent * (n - 1)).div_ceil(100).saturating_sub(1)
}

/// The bin, counted from the start of `bins`, that holds the value of rank `rank`.
fn percentile(bins: &[u32], rank: u64) -> Option<usize> {
    let mut seen = 0u64;
    for (index, &count) in bins.iter().enumerate() {
        seen += u64::from(count);
        if seen > rank {
            return Some(index);
        }
    }
    None
}

#[cfg(test)]
mod tests;
