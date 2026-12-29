//! The inverse transforms (7.13) on rows or columns side by side, with SSE4.1 or NEON. The
//! steps are those of `transform/steps.rs`, which run on any [`Lanes`]; here are the lanes. On
//! x86-64 the compiler doesn't find the instructions that multiply pairs of 16-bit numbers and
//! add the two products, nor the one that rounds a product, and SSE2 alone, which it may use,
//! has none that multiply or compare numbers of 32 bits. On aarch64 it kept the lanes of
//! plain arrays in memory between the steps, where a register holds one of these.
//!
//! The twins are the lanes in plain Rust, [`Narrow`] and [`Wide`].

use crate::transform::lanes::{Narrow, Wide};
use crate::transform::steps::Lanes;

/// Work on lanes.
pub(crate) trait Job {
    /// Does the work on lanes of type `V`. To be inlined, so that it is compiled for the
    /// instructions they use.
    fn run<V: Lanes>(self, has: V::Has);
}

/// Runs `job` on eight lanes of 16 bits, which every value must fit in.
pub(crate) fn narrow<J: Job>(job: J) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = super::x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::transform::narrow(job, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = super::aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::transform::narrow(job, has) };
    }
    job.run::<Narrow>(());
}

/// Runs `job` on four lanes of 32 bits.
pub(crate) fn wide<J: Job>(job: J) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = super::x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::transform::wide(job, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = super::aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::transform::wide(job, has) };
    }
    job.run::<Wide>(());
}

#[cfg(test)]
mod tests;
