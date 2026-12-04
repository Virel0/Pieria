use crate::{Error, Limit};

/// How much one file may make Pieria do, so a crafted file can't exhaust memory or recurse
/// without end. Every size, count and depth a file declares is checked here before Pieria acts on
/// it. The host app may tighten these; [`Limits::default`] suits the smallest devices Pieria runs
/// on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes one allocation may take.
    pub max_allocation: u64,
    /// The most entries one table or list may hold.
    pub max_elements: u64,
    /// How deeply structures may nest.
    pub max_depth: u32,
}

impl Default for Limits {
    /// 64 MiB in one allocation holds a large font attachment or cover image with room to
    /// spare, and fits beside an app on a set-top box. Eight million entries hold the sample
    /// table of a feature film many times over. Real files nest a dozen levels at most.
    fn default() -> Self {
        Self {
            max_allocation: 64 * 1024 * 1024,
            max_elements: 8_000_000,
            max_depth: 32,
        }
    }
}

impl Limits {
    /// `bytes` as a size to allocate, if it's within [`Limits::max_allocation`] and this machine
    /// can address it; `at` says where in the data the size came from.
    pub fn allocation(&self, bytes: u64, at: u64) -> Result<usize, Error> {
        within(bytes, self.max_allocation, at, Limit::Allocation)
    }

    /// `count` as a number of entries to hold, if it's within [`Limits::max_elements`].
    pub fn elements(&self, count: u64, at: u64) -> Result<usize, Error> {
        within(count, self.max_elements, at, Limit::Elements)
    }

    /// Whether structures may nest to `depth`.
    pub fn depth(&self, depth: u32, at: u64) -> Result<(), Error> {
        if depth > self.max_depth {
            return Err(Error::TooLarge {
                at,
                limit: Limit::Depth,
            });
        }
        Ok(())
    }
}

fn within(value: u64, max: u64, at: u64, limit: Limit) -> Result<usize, Error> {
    if value > max {
        return Err(Error::TooLarge { at, limit });
    }
    usize::try_from(value).map_err(|_| Error::TooLarge { at, limit })
}

#[cfg(test)]
mod tests;
