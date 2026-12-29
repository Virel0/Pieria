//! The vector code beside its twins, for the `scale` fuzz target to compare and the `speed`
//! example to time (see `docs/decisions/simd.md`). Not part of the crate's interface.

use pieria_core::{Error, Limits};

use crate::{Scaler, Settings, simd};

/// A scaler for each instruction set the processor can run, the twins' first.
pub fn scalers(settings: &Settings, limits: &Limits) -> Result<Vec<Scaler>, Error> {
    let sets = simd::sets().into_iter();
    sets.map(|at| Scaler::at(at, settings, limits)).collect()
}

/// The same of [`Scaler::deep`].
pub fn deep_scalers(settings: &Settings, limits: &Limits) -> Result<Vec<Scaler>, Error> {
    let sets = simd::sets().into_iter();
    sets.map(|at| Scaler::deep_at(at, settings, limits))
        .collect()
}
