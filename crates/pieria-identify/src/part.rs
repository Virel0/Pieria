//! Reading a file's parts: a stretch of it as a source of its own, and reads that stop at the end.

use std::io;

use pieria_core::{Error, Source};

/// A stretch of a source, read as if it were a whole file.
pub(crate) struct Part<'a, S: Source + ?Sized> {
    source: &'a S,
    at: u64,
    size: u64,
}

impl<'a, S: Source + ?Sized> Part<'a, S> {
    /// The bytes of `source` from `at` up to `end`.
    pub(crate) fn new(source: &'a S, at: u64, end: u64) -> Self {
        Self {
            source,
            at,
            size: end.saturating_sub(at),
        }
    }
}

impl<S: Source + ?Sized> Source for Part<'_, S> {
    fn size(&self) -> Option<u64> {
        Some(self.size)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.size.saturating_sub(offset);
        let len = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        match buf.get_mut(..len) {
            Some(buf) if len > 0 => self.source.read_at(self.at.saturating_add(offset), buf),
            _ => Ok(0),
        }
    }
}

/// Fills `buf` from `source` at `at` as far as the source goes, and says how much it filled.
pub(crate) fn fill<S: Source + ?Sized>(
    source: &S,
    at: u64,
    buf: &mut [u8],
) -> Result<usize, Error> {
    let mut have = 0;
    while let Some(rest) = buf.get_mut(have..).filter(|r| !r.is_empty()) {
        let at = at.saturating_add(have as u64);
        match source.read_at(at, rest) {
            Ok(0) => break,
            Ok(n) => have = have.saturating_add(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Read { at, kind: e.kind() }),
        }
    }
    Ok(have)
}

/// Up to `len` bytes of `source` from `at`.
pub(crate) fn read<S: Source + ?Sized>(source: &S, at: u64, len: usize) -> Result<Vec<u8>, Error> {
    let left = source.size().map_or(u64::MAX, |s| s.saturating_sub(at));
    let mut bytes = vec![0; usize::try_from(left).unwrap_or(usize::MAX).min(len)];
    let have = fill(source, at, &mut bytes)?;
    bytes.truncate(have);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_ends_where_it_says() {
        let file: Vec<u8> = (0..100).collect();
        let part = Part::new(&file, 10, 20);
        assert_eq!(part.size(), Some(10));
        assert_eq!(read(&part, 0, 50).unwrap(), (10..20).collect::<Vec<u8>>());
        assert_eq!(read(&part, 7, 50).unwrap(), vec![17, 18, 19]);
        assert!(read(&part, 10, 5).unwrap().is_empty());
        assert!(read(&Part::new(&file, 98, 200), 0, 9).unwrap() == [98, 99]);
    }
}
