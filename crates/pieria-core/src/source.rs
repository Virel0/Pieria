use std::io;

use crate::Error;

/// Where Pieria reads a file's bytes from. Pieria never opens files or connections itself: the
/// host app hands it a source, such as a local file, a byte buffer, or its own network reader.
///
/// Reads take `&self` and name their offset, so several readers can share one source without a
/// seek position to fight over.
pub trait Source {
    /// The source's length in bytes, if it's known (a live stream's isn't).
    fn size(&self) -> Option<u64>;

    /// Reads up to `buf.len()` bytes starting at `offset`, and says how many it read. Zero
    /// means the source ends at `offset`, or `buf` is empty.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;

    /// How much a [`Buffered`](crate::Buffered) reader should read of this source at once: a
    /// whole [`WINDOW`](crate::WINDOW) unless the source says less, as one whose every byte
    /// counts does.
    fn read_ahead(&self) -> usize {
        crate::WINDOW
    }

    /// A second file that completes this one, where a format keeps part of a stream apart:
    /// a WavPack correction (`.wvc`) file beside its `.wv` file. `None` unless the host knows
    /// of one, as a host that opened the file by name can (`docs/decisions/wavpack-hybrid.md`).
    fn companion(&self) -> Option<&(dyn Source + Sync)> {
        None
    }
}

impl Source for [u8] {
    fn size(&self) -> Option<u64> {
        u64::try_from(self.len()).ok()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let Ok(start) = usize::try_from(offset) else {
            return Ok(0);
        };
        let Some(rest) = self.get(start..) else {
            return Ok(0);
        };
        let n = rest.len().min(buf.len());
        if let (Some(to), Some(from)) = (buf.get_mut(..n), rest.get(..n)) {
            to.copy_from_slice(from);
        }
        Ok(n)
    }
}

impl Source for Vec<u8> {
    fn size(&self) -> Option<u64> {
        self.as_slice().size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.as_slice().read_at(offset, buf)
    }
}

/// Every platform Pieria builds for is Unix, where a file can be read at an offset without
/// moving a shared position.
#[cfg(unix)]
impl Source for std::fs::File {
    fn size(&self) -> Option<u64> {
        self.metadata().ok().map(|m| m.len())
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(self, buf, offset)
    }
}

/// Fills `buf` from `source` starting at `offset`, or says why it couldn't: the source ended
/// first ([`Error::Truncated`], at the byte where it ended) or failed ([`Error::Read`]).
pub fn read_exact_at<S: Source + ?Sized>(
    source: &S,
    offset: u64,
    buf: &mut [u8],
) -> Result<(), Error> {
    let mut done = 0;
    while let Some(rest) = buf.get_mut(done..).filter(|rest| !rest.is_empty()) {
        let at = offset.saturating_add(u64::try_from(done).unwrap_or(u64::MAX));
        match source.read_at(at, rest) {
            Ok(0) => return Err(Error::Truncated { at }),
            Ok(n) => done = done.saturating_add(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Read { at, kind: e.kind() }),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
