//! How many threads a job may use, as the host chooses: `docs/decisions/threads.md`.

use std::num::NonZeroUsize;

/// How many threads a job decodes on at once, 1 to [`Threads::MAX`]. With 1, no thread is
/// started and the job runs on the calling thread alone; with more, a reading thread is started
/// beside the decoding ones. Every count gives the same output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Threads(NonZeroUsize);

impl Threads {
    /// The calling thread alone.
    pub const ONE: Self = Self(NonZeroUsize::MIN);

    /// The most threads a job may be given.
    pub const MAX: usize = 64;

    /// The most threads [`Threads::default`] gives.
    pub const DEFAULT_MAX: usize = 4;

    /// `count` threads, taken as 1 if 0 and as [`Threads::MAX`] if more.
    pub fn new(count: usize) -> Self {
        NonZeroUsize::new(count.min(Self::MAX)).map_or(Self::ONE, Self)
    }

    /// How many.
    pub fn get(self) -> usize {
        self.0.get()
    }
}

impl Default for Threads {
    /// What the processor offers, at most [`Threads::DEFAULT_MAX`]: a host that runs several
    /// jobs at once may want fewer.
    fn default() -> Self {
        let offered = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
        Self::new(offered.min(Self::DEFAULT_MAX))
    }
}
