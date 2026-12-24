//! Which coding tools a stream reached, counted in debug builds only, so the tests can say
//! what the streams they decode cover. A release build counts nothing.

mod list;

use list::TOOLS;
pub use list::Tool;

/// The counts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tools {
    #[cfg(debug_assertions)]
    counts: Vec<u64>,
}

impl Tools {
    /// Counts one use of `tool`.
    #[inline(always)]
    pub(crate) fn hit(&mut self, tool: Tool) {
        #[cfg(debug_assertions)]
        {
            if self.counts.is_empty() {
                self.counts = vec![0; TOOLS];
            }
            if let Some(c) = self.counts.get_mut(tool as usize) {
                *c += 1;
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = tool;
    }

    /// Counts the uses `other` counted too.
    pub(crate) fn add(&mut self, other: &Self) {
        #[cfg(debug_assertions)]
        {
            self.counts.resize(TOOLS, 0);
            let counts = self.counts.iter_mut().zip(&other.counts);
            counts.for_each(|(to, n)| *to += n);
        }
        #[cfg(not(debug_assertions))]
        let _ = other;
    }

    /// Counts one use of `tool` if `when`.
    #[inline(always)]
    pub(crate) fn hit_if(&mut self, when: bool, tool: Tool) {
        if when {
            self.hit(tool);
        }
    }

    /// How often `tool` was used.
    #[cfg(debug_assertions)]
    pub(crate) fn count(&self, tool: Tool) -> u64 {
        self.counts.get(tool as usize).copied().unwrap_or(0)
    }
}
