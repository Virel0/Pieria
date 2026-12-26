//! Finished rows copied to the picture other threads read: on x86-64 with stores that go past
//! the caches. An ordinary store to memory no cache holds reads it in first, to write it back
//! later, and what a cache held goes to make room for it. The copy is ordered before anything the
//! thread does after it, so saying the rows are there, as [`crate::frame::shared::Plane`] does,
//! is enough for another thread to read them. aarch64 has no such stores by themselves.

#[cfg(target_arch = "x86_64")]
use super::x86;
use crate::sample::Deep;

/// Copies `from` over `to`, which are of one length; where they aren't, nothing is written.
pub(crate) fn stream(from: &[u8], to: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() && from.len() == to.len() {
        // SAFETY: the function needs SSE2, which the processor was just asked for.
        return unsafe { x86::stream::bytes(from, to) };
    }
    stream_twin(from, to);
}

/// [`stream`] for samples above 8 bits.
pub(super) fn deep<const B: u32>(from: &[Deep<B>], to: &mut [Deep<B>]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() && from.len() == to.len() {
        // SAFETY: as for `stream`.
        return unsafe { x86::stream::deep(from, to) };
    }
    stream_twin(from, to);
}

/// [`stream`] in plain Rust, for any samples: its twin.
pub(crate) fn stream_twin<S: Copy>(from: &[S], to: &mut [S]) {
    if from.len() == to.len() {
        to.copy_from_slice(from);
    }
}

#[cfg(test)]
mod tests;
