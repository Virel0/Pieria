//! A source that serves small reads from a window it fills in larger ones.

use std::cell::RefCell;
use std::io;

use crate::Source;

/// How much a [`Buffered`] source reads at once, unless the source asks for less
/// ([`Source::read_ahead`]).
pub const WINDOW: usize = 64 * 1024;

/// Wraps a source so that small reads close together, such as walking element headers, cost
/// one read of the underlying source per [`WINDOW`] instead of one each. Reads at least a
/// window long go straight through.
pub struct Buffered<'a, S: Source + ?Sized> {
    source: &'a S,
    size: usize,
    window: RefCell<Window>,
}

/// The bytes last read, and where they start.
struct Window {
    start: u64,
    bytes: Vec<u8>,
}

impl<'a, S: Source + ?Sized> Buffered<'a, S> {
    /// A buffered view of `source`.
    pub fn new(source: &'a S) -> Self {
        Self {
            source,
            size: source.read_ahead().clamp(1, WINDOW),
            window: RefCell::new(Window {
                start: 0,
                bytes: Vec::new(),
            }),
        }
    }
}

impl<S: Source + ?Sized> Source for Buffered<'_, S> {
    fn size(&self) -> Option<u64> {
        self.source.size()
    }

    fn read_ahead(&self) -> usize {
        self.source.read_ahead()
    }

    fn companion(&self) -> Option<&(dyn Source + Sync)> {
        self.source.companion()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if buf.len() >= self.size {
            return self.source.read_at(offset, buf);
        }
        let mut window = self.window.borrow_mut();
        if !window.covers(offset, buf.len(), self.size) {
            window.fill(self.source, offset, self.size)?;
        }
        let from = usize::try_from(offset - window.start).unwrap_or(usize::MAX);
        let held = window.bytes.get(from..).unwrap_or_default();
        let n = held.len().min(buf.len());
        if let (Some(to), Some(src)) = (buf.get_mut(..n), held.get(..n)) {
            to.copy_from_slice(src);
        }
        Ok(n)
    }
}

impl Window {
    /// Reads a window of `size` bytes from `offset`, as far as the source goes: a shorter one
    /// means the source ends inside it.
    fn fill<S: Source + ?Sized>(&mut self, source: &S, offset: u64, size: usize) -> io::Result<()> {
        self.bytes.resize(size, 0);
        self.start = offset;
        let mut have = 0;
        while let Some(rest) = self.bytes.get_mut(have..).filter(|r| !r.is_empty()) {
            let at = offset.saturating_add(u64::try_from(have).unwrap_or(u64::MAX));
            match source.read_at(at, rest) {
                Ok(0) => break,
                Ok(n) => have += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.bytes.clear();
                    return Err(e);
                }
            }
        }
        self.bytes.truncate(have);
        Ok(())
    }

    /// Whether the window, filled with up to `size` bytes, holds `len` bytes from `offset`, or all
    /// it could of them because the source ended inside it.
    fn covers(&self, offset: u64, len: usize, size: usize) -> bool {
        let held = u64::try_from(self.bytes.len()).unwrap_or(u64::MAX);
        let end = self.start.saturating_add(held);
        let want = offset.saturating_add(u64::try_from(len).unwrap_or(u64::MAX));
        let short = self.bytes.len() < size;
        offset >= self.start && (want <= end || (short && offset <= end)) && !self.bytes.is_empty()
    }
}

#[cfg(test)]
mod tests;
