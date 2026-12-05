//! The LFE channel's interpolation (ETSI TS 102 114, C.3.7): each decimated sample becomes 64 or
//! 128 samples through a 512-tap filter of D.8, as `LFF` chooses, with the decimated samples of
//! the subframes before as history.

mod coefficients;

/// The most decimated samples a filter looks back over: 512 taps at 64 times interpolation.
const HISTORY: usize = 8;

/// The 512 coefficients of a filter from the first 256 that D.8 prints, coefficient 511 − i
/// equal to i, as `f32` by phase: phase k's taps are k, k + F, k + 2F and so on, for
/// interpolation by F = 512 / `R`.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; k + j·F stays under 512 for F phases of R taps, and it \
              or 511 less it is under 256"
)]
const fn phases<const F: usize, const R: usize>(printed: &[f64; 256]) -> [[f32; R]; F] {
    let mut out = [[0.0; R]; F];
    let mut k = 0;
    while k < F {
        let mut j = 0;
        while j < R {
            let i = k + j * F;
            out[k][j] = if i < 256 {
                printed[i]
            } else {
                printed[511 - i]
            } as f32;
            j += 1;
        }
        k += 1;
    }
    out
}

/// The filter for 64 times interpolation, by phase.
static X64: [[f32; 8]; 64] = phases(&coefficients::X64);
/// The filter for 128 times interpolation, by phase.
static X128: [[f32; 4]; 128] = phases(&coefficients::X128);

/// The LFE channel's interpolator: the last decimated samples, newest first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Interpolator {
    history: [f32; HISTORY],
}

impl Interpolator {
    /// Interpolates `decimated` samples by `factor`, 64 or 128, into `out`, which holds `factor`
    /// samples for each.
    pub(crate) fn run(&mut self, factor: usize, decimated: &[f32], out: &mut [f32]) {
        let factor = if factor == 128 { 128 } else { 64 };
        for (&sample, block) in decimated.iter().zip(out.chunks_exact_mut(factor)) {
            self.history.copy_within(..HISTORY - 1, 1);
            if let Some(newest) = self.history.first_mut() {
                *newest = sample;
            }
            // Output k of the block sums sample j back times tap k + j·factor.
            if factor == 128 {
                interpolate(&self.history, &X128, block);
            } else {
                interpolate(&self.history, &X64, block);
            }
        }
    }
}

/// One decimated sample's interpolated block: each phase's taps over the newest samples.
fn interpolate<const R: usize>(history: &[f32; HISTORY], phases: &[[f32; R]], block: &mut [f32]) {
    for (slot, taps) in block.iter_mut().zip(phases) {
        *slot = history.iter().zip(taps).map(|(x, c)| x * c).sum();
    }
}

#[cfg(test)]
mod tests;
