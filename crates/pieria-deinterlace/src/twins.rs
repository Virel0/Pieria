//! The vector code beside its twins, for the `deinterlace` fuzz target to compare and the `speed`
//! example to time (see `docs/decisions/simd.md`). Not part of the crate's interface.

use pieria_core::{Limits, Threads};

use crate::{Deinterlacer, simd};

/// A deinterlacer for each instruction set the processor can run, the twins' first.
pub fn deinterlacers(limits: &Limits) -> Vec<Deinterlacer> {
    let sets = simd::sets().into_iter();
    sets.map(|at| Deinterlacer::at(at, Threads::ONE, limits))
        .collect()
}
