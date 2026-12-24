//! What each picture's decoding found, by the picture's place in decoding order, so the stats
//! as they stood at any picture handed on can be told even when later pictures were decoded
//! too: with threads, a sink that fails is only found to fail after pictures one thread would
//! never have started have been decoded.

use std::collections::VecDeque;

use super::job::Found;

/// The pictures' findings, the oldest summed into one.
#[derive(Debug, Default)]
pub(crate) struct Ledger {
    /// The first picture held apart.
    base: u64,
    /// The findings of the pictures before it, summed.
    before: Found,
    /// Each picture's from `base` on, `None` until it is back.
    held: VecDeque<Option<Found>>,
}

impl Ledger {
    /// The number the next picture gets: how many came before it.
    pub(crate) fn next(&self) -> u64 {
        self.base + self.held.len() as u64
    }

    /// How many pictures are held apart.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held.len()
    }

    /// Opens an entry for the next picture.
    pub(crate) fn open(&mut self) -> u64 {
        self.held.push_back(None);
        self.next() - 1
    }

    /// Records what picture `index` found.
    pub(crate) fn record(&mut self, index: u64, found: Found) {
        let at = index
            .checked_sub(self.base)
            .and_then(|i| usize::try_from(i).ok());
        if let Some(slot) = at.and_then(|i| self.held.get_mut(i)) {
            *slot = Some(found);
        }
    }

    /// The findings of the first `n` pictures, as far as they are back.
    pub(crate) fn sum_before(&self, n: u64) -> Found {
        let take = usize::try_from(n.saturating_sub(self.base)).unwrap_or(usize::MAX);
        self.held
            .iter()
            .take(take)
            .flatten()
            .fold(self.before, |s, d| s.plus(*d))
    }

    /// Sums into one the pictures before `n` that are back, as no picture before it will be
    /// asked about apart again.
    pub(crate) fn settle_before(&mut self, n: u64) {
        while self.base < n
            && let Some(Some(d)) = self.held.front()
        {
            self.before = self.before.plus(*d);
            self.held.pop_front();
            self.base += 1;
        }
    }
}
