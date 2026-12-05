//! Walking the chunks of a RIFF or IFF file: a 4-byte name, a 4-byte size (little-endian in
//! RIFF, big-endian in IFF), the contents, and a pad byte after contents of odd length.

use pieria_core::{Error, Limits, Source, read_exact_at};

/// One chunk's name, where its contents start, and their size as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Chunk {
    pub(crate) id: [u8; 4],
    pub(crate) at: u64,
    pub(crate) size: u32,
}

/// The chunks of a file, one after another from some byte.
pub(crate) struct Chunks<'a> {
    limits: &'a Limits,
    next: u64,
    big_endian: bool,
    count: u64,
}

impl<'a> Chunks<'a> {
    /// The chunks from byte `from`, with sizes in the given byte order, within `limits`.
    pub(crate) fn new(from: u64, big_endian: bool, limits: &'a Limits) -> Self {
        Self {
            limits,
            next: from,
            big_endian,
            count: 0,
        }
    }

    /// The next chunk, or `None` where the source ends before another chunk's header. The walk
    /// goes on past its contents and pad byte, unless [`Chunks::skip`] says otherwise.
    pub(crate) fn next<S: Source + ?Sized>(&mut self, source: &S) -> Result<Option<Chunk>, Error> {
        let at = self.next;
        let mut header = [0u8; 8];
        match read_exact_at(source, at, &mut header) {
            Ok(()) => {}
            Err(Error::Truncated { .. }) => return Ok(None),
            Err(e) => return Err(e),
        }
        self.count += 1;
        self.limits.elements(self.count, at)?;
        let [a, b, c, d, s0, s1, s2, s3] = header;
        let size = if self.big_endian {
            u32::from_be_bytes([s0, s1, s2, s3])
        } else {
            u32::from_le_bytes([s0, s1, s2, s3])
        };
        let chunk = Chunk {
            id: [a, b, c, d],
            at: at + 8,
            size,
        };
        self.skip(chunk.at, u64::from(size));
        Ok(Some(chunk))
    }

    /// Goes on from contents at `at` of `size` bytes, rather than the size the chunk gave.
    pub(crate) fn skip(&mut self, at: u64, size: u64) {
        self.next = at.saturating_add(size).saturating_add(size & 1);
    }
}

/// Reads `N` bytes of a chunk's contents at `at`, of `size` bytes, zero beyond its end, or says
/// it's shorter than `min` bytes.
pub(crate) fn contents<S: Source + ?Sized, const N: usize>(
    source: &S,
    chunk: Chunk,
    min: u32,
    what: &'static str,
) -> Result<[u8; N], Error> {
    if chunk.size < min {
        return Err(Error::Invalid { at: chunk.at, what });
    }
    let mut bytes = [0u8; N];
    let n = usize::try_from(chunk.size).unwrap_or(N).min(N);
    read_exact_at(source, chunk.at, bytes.get_mut(..n).unwrap_or_default())?;
    Ok(bytes)
}
