//! RIFF's chunks and lists, as Microsoft's AVI RIFF File Reference describes them: a
//! four-character code, a 32-bit little-endian size, the data, and a pad byte after data of odd
//! size. A list's data starts with its own four-character type.

use pieria_core::{Error, Limits, Source, read_exact_at};

/// A four-character code, as the file stores it.
pub type FourCc = [u8; 4];

/// A chunk's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// Its four-character code.
    pub id: FourCc,
    /// The size of its data, without the pad byte.
    pub size: u32,
    /// Where its header starts.
    pub at: u64,
}

impl Header {
    /// Where its data starts.
    pub(crate) fn data_at(&self) -> u64 {
        self.at.saturating_add(8)
    }

    /// Where its data ends.
    pub(crate) fn end(&self) -> u64 {
        self.data_at().saturating_add(u64::from(self.size))
    }

    /// Where the next chunk starts: after its data and any pad byte.
    pub(crate) fn next(&self) -> u64 {
        self.end().saturating_add(u64::from(self.size & 1))
    }
}

/// Reads the chunk header at `at`.
pub(crate) fn header<S: Source + ?Sized>(source: &S, at: u64) -> Result<Header, Error> {
    let mut b = [0u8; 8];
    read_exact_at(source, at, &mut b)?;
    let [a, b0, c, d, s0, s1, s2, s3] = b;
    Ok(Header {
        id: [a, b0, c, d],
        size: u32::from_le_bytes([s0, s1, s2, s3]),
        at,
    })
}

/// The type of the list whose header is `h`.
pub(crate) fn list_type<S: Source + ?Sized>(source: &S, h: &Header) -> Result<FourCc, Error> {
    if h.size < 4 {
        return Err(Error::Invalid {
            at: h.at,
            what: "a list too short for its type",
        });
    }
    let mut kind = [0u8; 4];
    read_exact_at(source, h.data_at(), &mut kind)?;
    Ok(kind)
}

/// The data of the chunk whose header is `h`, read whole within `limits`.
pub(crate) fn body<S: Source + ?Sized>(
    source: &S,
    h: &Header,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let mut data = vec![0u8; limits.allocation(u64::from(h.size), h.at)?];
    read_exact_at(source, h.data_at(), &mut data)?;
    Ok(data)
}

/// The chunks held in `bytes`, the data of a list after its type, which starts at byte `at` of
/// the file: each with its header and data, as far as whole chunks go. A chunk whose size runs
/// past the bytes ends the walk with an error.
pub(crate) fn chunks(bytes: &[u8], at: u64) -> Chunks<'_> {
    Chunks { bytes, read: 0, at }
}

/// See [`chunks`].
pub(crate) struct Chunks<'a> {
    bytes: &'a [u8],
    read: usize,
    at: u64,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<(Header, &'a [u8]), Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.bytes.get(self.read..)?;
        // A trailing byte or few, too short for a header, is padding.
        let [a, b, c, d, s0, s1, s2, s3, data @ ..] = rest else {
            self.read = self.bytes.len();
            return None;
        };
        let header = Header {
            id: [*a, *b, *c, *d],
            size: u32::from_le_bytes([*s0, *s1, *s2, *s3]),
            at: self.at.saturating_add(self.read as u64),
        };
        let size = usize::try_from(header.size).unwrap_or(usize::MAX);
        let Some(body) = data.get(..size) else {
            self.read = self.bytes.len();
            return Some(Err(Error::Truncated {
                at: self.at.saturating_add(self.bytes.len() as u64),
            }));
        };
        let step = 8usize.saturating_add(size).saturating_add(size & 1);
        self.read = self.read.saturating_add(step);
        Some(Ok((header, body)))
    }
}
