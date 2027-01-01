//! The source a check reads through: it holds the whole check to the host's limits on bytes and
//! time, gives each part its share, and keeps what was read, since every part reads the header
//! again and the tracks of a file lie side by side.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pieria_core::Source;

/// What is asked of the source at once at the least, and what is kept: small, as most of a film's
/// bytes are pictures that are stepped over, with a header between every two.
pub(crate) const PAGE: usize = 8 * 1024;

/// The most asked for at once, where reads follow one another or ask for more themselves.
const RUN: usize = 256 * 1024;

/// How far a run of reads that follow one another is read ahead.
const AHEAD: u64 = 8;

/// The most kept of what was read.
const KEPT: usize = 64 * 1024 * 1024;

/// Why reading stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// A part's share of the bytes, or all of them, were read.
    Bytes,
    /// The time was up.
    Time,
    /// The source itself failed, at this byte.
    Source(u64, io::ErrorKind),
}

/// `inner`, read within limits.
pub(crate) struct Bounded<'a, S: ?Sized> {
    inner: &'a S,
    size: Option<u64>,
    deadline: Option<Instant>,
    state: Mutex<State>,
}

struct State {
    pages: BTreeMap<u64, Page>,
    /// Bytes kept in `pages`.
    kept: usize,
    /// Counts reads, for dropping the page read longest ago.
    clock: u64,
    used: u64,
    reads: u64,
    /// The most that may be read in all, and now.
    most: u64,
    ceiling: u64,
    stop: Option<Stop>,
    /// The page after the last one asked for, and how many to ask for if it's next.
    next: u64,
    run: u64,
}

struct Page {
    bytes: Vec<u8>,
    last_used: u64,
}

impl<'a, S: Source + ?Sized> Bounded<'a, S> {
    pub(crate) fn new(inner: &'a S, max_bytes: u64, max_time: Duration, began: Instant) -> Self {
        Self {
            inner,
            size: inner.size(),
            deadline: began.checked_add(max_time),
            state: Mutex::new(State {
                pages: BTreeMap::new(),
                kept: 0,
                clock: 0,
                used: 0,
                reads: 0,
                most: max_bytes,
                ceiling: max_bytes,
                stop: None,
                next: u64::MAX,
                run: 1,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        // The state is whole between any two statements that could panic, of which there are none.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the next part read `bytes` more, or what is left if that's less.
    pub(crate) fn allow(&self, bytes: u64) {
        let mut state = self.state();
        state.ceiling = state.used.saturating_add(bytes).min(state.most);
        if state.stop == Some(Stop::Bytes) {
            state.stop = None;
        }
    }

    /// Why reading stopped since the last [`allow`](Self::allow), if it did. Time that is up, and a
    /// source that failed, stay so.
    pub(crate) fn stopped(&self) -> Option<Stop> {
        let late = self.late();
        let mut state = self.state();
        if late && !matches!(state.stop, Some(Stop::Source(..))) {
            state.stop = Some(Stop::Time);
        }
        state.stop
    }

    /// Bytes read, and how many reads they took.
    pub(crate) fn count(&self) -> (u64, u64) {
        let state = self.state();
        (state.used, state.reads)
    }

    /// How many bytes are left of all.
    pub(crate) fn left(&self) -> u64 {
        let state = self.state();
        state.most.saturating_sub(state.used)
    }

    fn late(&self) -> bool {
        self.deadline.is_some_and(|end| Instant::now() >= end)
    }
}

/// The error a stop reads as: of a kind no source gives by itself, though [`Bounded::stopped`] is
/// what tells.
fn refused() -> io::Error {
    io::Error::from(io::ErrorKind::QuotaExceeded)
}

impl State {
    /// Copies what page `number` holds from `skip` on into `buf`; `None` if it isn't kept.
    fn copy(&mut self, number: u64, skip: usize, buf: &mut [u8]) -> Option<usize> {
        self.clock = self.clock.saturating_add(1);
        let page = self.pages.get_mut(&number)?;
        page.last_used = self.clock;
        let from = page.bytes.get(skip..).unwrap_or_default();
        let n = from.len().min(buf.len());
        if let (Some(to), Some(from)) = (buf.get_mut(..n), from.get(..n)) {
            to.copy_from_slice(from);
        }
        Some(n)
    }

    /// Reads from `source` the pages from `number` on that aren't kept, as many as a reader that
    /// wants `wanted` bytes there is likely to use.
    fn fetch<S: Source + ?Sized>(
        &mut self,
        source: &S,
        size: Option<u64>,
        number: u64,
        wanted: usize,
    ) -> io::Result<()> {
        let page = PAGE as u64;
        self.run = if number == self.next {
            (self.run * 2).min(AHEAD)
        } else {
            1
        };
        let wanted = (wanted as u64).div_ceil(page).max(self.run);
        let mut count = 1;
        while count < wanted.min((RUN / PAGE) as u64)
            && !self.pages.contains_key(&number.saturating_add(count))
        {
            count += 1;
        }
        let at = number.saturating_mul(page);
        let end = at.saturating_add(count * page);
        let end = size.map_or(end, |size| end.min(size.max(at)));
        let left = self.ceiling.saturating_sub(self.used);
        // A page is kept whole, so what's left is used only as far as whole pages go.
        let end = if end - at > left {
            at + left / page * page
        } else {
            end
        };
        if end == at && size.is_none_or(|size| at < size) {
            self.stop = Some(Stop::Bytes);
            return Err(refused());
        }
        let mut bytes = vec![0; usize::try_from(end - at).unwrap_or(0)];
        let mut have = 0;
        while let Some(rest) = bytes.get_mut(have..).filter(|rest| !rest.is_empty()) {
            self.reads = self.reads.saturating_add(1);
            let n = match source.read_at(at.saturating_add(have as u64), rest) {
                Ok(n) => n.min(rest.len()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.stop = Some(Stop::Source(at.saturating_add(have as u64), e.kind()));
                    return Err(e);
                }
            };
            self.used = self.used.saturating_add(n as u64);
            have += n;
            if n == 0 {
                break;
            }
        }
        bytes.truncate(have);
        self.next = number.saturating_add((have as u64).div_ceil(page));
        if have == 0 {
            self.keep(number, Vec::new());
        }
        for (i, piece) in bytes.chunks(PAGE).enumerate() {
            self.keep(number.saturating_add(i as u64), piece.to_vec());
        }
        Ok(())
    }

    fn keep(&mut self, number: u64, bytes: Vec<u8>) {
        while self.kept.saturating_add(bytes.len()) > KEPT {
            let oldest = self.pages.iter().min_by_key(|(_, p)| p.last_used);
            let Some(page) = oldest.map(|(&n, _)| n).and_then(|n| self.pages.remove(&n)) else {
                break;
            };
            self.kept = self.kept.saturating_sub(page.bytes.len());
        }
        self.kept = self.kept.saturating_add(bytes.len());
        let last_used = self.clock;
        let page = Page { bytes, last_used };
        if let Some(old) = self.pages.insert(number, page) {
            self.kept = self.kept.saturating_sub(old.bytes.len());
        }
    }
}

impl<S: Source + ?Sized> Source for Bounded<'_, S> {
    fn size(&self) -> Option<u64> {
        self.size
    }

    /// Little, as it is in the page already: a header that is wanted alone shouldn't bring the page
    /// after its own.
    fn read_ahead(&self) -> usize {
        PAGE / 8
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.size.is_some_and(|size| offset >= size) {
            return Ok(0);
        }
        if matches!(self.stopped(), Some(Stop::Time | Stop::Source(..))) {
            return Err(refused());
        }
        let number = offset / PAGE as u64;
        let skip = usize::try_from(offset % PAGE as u64).unwrap_or(0);
        let mut state = self.state();
        if let Some(n) = state.copy(number, skip, buf) {
            return Ok(n);
        }
        let wanted = skip.saturating_add(buf.len());
        state.fetch(self.inner, self.size, number, wanted)?;
        Ok(state.copy(number, skip, buf).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests;
