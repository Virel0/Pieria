//! Reading a symbol of four (8.2.6), as which nearly all of a block's coefficients are read:
//! the ends of the four symbols' parts of the range are worked out at once, and so are the
//! CDF's new entries.
//!
//! One symbol is too little to ask for each time whether the processor has the instructions.
//! So the loop over a block's coefficients is a [`Job`], which [`run`] compiles for them as a
//! whole and gives the [`Four`] to read with.

/// A CDF of four symbols: the entries, the last of which is 32768, and the count of symbols
/// read with it, 32 at most. The other three lie between the two ends, 0 and 32768, and never
/// at one: all of the defaults do, and adapting one moves it only part of the way to an end.
pub(crate) type Cdf4 = [u16; 5];

/// A symbol, and its part of the range: from `cur` up to `prev`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) symbol: u32,
    pub(crate) cur: u32,
    pub(crate) prev: u32,
}

/// What reads symbols of four.
pub(crate) trait Four: Copy {
    /// The symbol `cdf` gives for `SymbolValue`, which the top 16 bits of `window` hold, and
    /// `SymbolRange` `range`, which is between 32768 and 65535 and above it. Adapts `cdf` to
    /// it if `adapting`.
    fn read(self, cdf: &mut Cdf4, window: u64, range: u32, adapting: bool) -> Part;
}

/// Work that reads symbols of four.
pub(crate) trait Job {
    /// What it gives.
    type Out;

    /// Does the work, reading with `four`. To be inlined, so that it is compiled for the
    /// instructions `four` uses.
    fn run<F: Four>(self, four: F) -> Self::Out;
}

/// Runs `job` with the instructions the processor has.
#[inline(always)]
pub(crate) fn run<J: Job>(job: J) -> J::Out {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = super::x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::symbols::run(job, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = super::aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::symbols::run(job, has) };
    }
    job.run(Twin)
}

/// [`Four`] in plain Rust.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Twin;

impl Four for Twin {
    #[inline(always)]
    fn read(self, cdf: &mut Cdf4, window: u64, range: u32, adapting: bool) -> Part {
        crate::ec::part(cdf, (window >> 48) as u32, range, adapting)
    }
}

/// How a CDF of `count` symbols read adapts: the shift that gives how far its entries move,
/// and what is added in each lane from the symbol on, so that `c - ((c + add) >> shift)`,
/// the shift arithmetic, is `c + ((32768 - c) >> shift)`, rounded as that is.
#[inline(always)]
pub(super) fn rate(count: u16) -> (u32, u64) {
    // 32768 and `( 1 << shift ) - 1`, in each lane.
    const ADD: [u64; 4] = [
        0x801F_801F_801F_801F,
        0x803F_803F_803F_803F,
        0x807F_807F_807F_807F,
        0x807F_807F_807F_807F,
    ];
    let more = usize::from(count >> 4) & 3;
    (5 + more as u32, ADD.get(more).copied().unwrap_or_default())
}

/// The part of the range symbol `at / 16` has, from where the four end, the first in the
/// lowest 16 bits.
#[inline(always)]
pub(super) fn part_at(ends: u64, range: u32, at: u32) -> Part {
    let at = at & 48;
    let starts = ends << 16 | u64::from(range);
    Part {
        symbol: at >> 4,
        cur: u32::from((ends >> at) as u16),
        prev: u32::from((starts >> at) as u16),
    }
}

#[cfg(test)]
mod tests;
