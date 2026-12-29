//! Atoms (boxes), as Apple's QuickTime File Format specification describes them: a 32-bit size
//! and a four-character type, the size 1 meaning a 64-bit size follows, and 0, at the top level
//! only, meaning the atom runs to the end of the file.

use std::fmt;

use pieria_core::{Error, Limits, Source, read_exact_at};

/// A four-character code: an atom's type, a brand, a codec, a handler.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FourCc(pub [u8; 4]);

impl fmt::Debug for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FourCc({})", self.0.escape_ascii())
    }
}

impl FourCc {
    /// The code as four bytes, for comparing with a literal such as `*b"avc1"`.
    pub fn bytes(self) -> [u8; 4] {
        self.0
    }
}

/// An atom's header: its type, where its data starts, and where it ends (None for a top-level
/// atom of size 0, which runs to the end of the file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub kind: [u8; 4],
    pub data_at: u64,
    pub end: Option<u64>,
}

/// The header of the top-level atom at byte `at` of `source`.
pub(crate) fn read_header<S: Source + ?Sized>(source: &S, at: u64) -> Result<Header, Error> {
    let mut head = [0; 8];
    read_exact_at(source, at, &mut head)?;
    let [s0, s1, s2, s3, k0, k1, k2, k3] = head;
    let kind = [k0, k1, k2, k3];
    let (size, header_len) = match u32::from_be_bytes([s0, s1, s2, s3]) {
        0 => {
            return Ok(Header {
                kind,
                data_at: at.saturating_add(8),
                end: None,
            });
        }
        1 => {
            let mut wide = [0; 8];
            read_exact_at(source, at.saturating_add(8), &mut wide)?;
            (u64::from_be_bytes(wide), 16)
        }
        size => (u64::from(size), 8),
    };
    if size < header_len {
        return Err(Error::Invalid {
            at,
            what: "an atom smaller than its own header",
        });
    }
    let end = at.checked_add(size).ok_or(Error::Invalid {
        at,
        what: "an atom running past any possible file",
    })?;
    Ok(Header {
        kind,
        data_at: at.saturating_add(header_len),
        end: Some(end),
    })
}

/// A top-level atom's place in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Atom {
    /// Its type.
    pub kind: FourCc,
    /// Where its header starts.
    pub at: u64,
    /// Where its data starts.
    pub data_at: u64,
    /// Where it says it ends, which may be past the file's end.
    pub end: u64,
}

/// Calls `each` with every top-level atom of `source` in order, by their headers alone, within
/// `limits`, and gives where they stop: at the file's end or past it, or before bytes that can't
/// be an atom. An error of `each`'s ends it.
pub fn each_atom<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    mut each: impl FnMut(Atom) -> Result<(), Error>,
) -> Result<u64, Error> {
    let size = source.size().unwrap_or(u64::MAX);
    let (mut at, mut step) = (0, 0);
    while at < size {
        step += 1;
        limits.elements(step, at)?;
        let header = match read_header(source, at) {
            Ok(header) => header,
            Err(e @ Error::Read { .. }) => return Err(e),
            Err(_) => break,
        };
        let end = header.end.unwrap_or(size);
        each(Atom {
            kind: FourCc(header.kind),
            at,
            data_at: header.data_at,
            end,
        })?;
        at = end;
    }
    Ok(at)
}

/// A top-level atom's whole data, within the limits, after checking the source holds it.
pub(crate) fn read_body<S: Source + ?Sized>(
    source: &S,
    header: &Header,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let end = header.end.or(source.size()).ok_or(Error::Unsupported {
        at: header.data_at,
        what: "an atom running to the end of a source of unknown length",
    })?;
    if let Some(total) = source.size()
        && end > total
    {
        return Err(Error::Truncated { at: total });
    }
    let size = end.saturating_sub(header.data_at);
    let mut body = vec![0; limits.allocation(size, header.data_at)?];
    read_exact_at(source, header.data_at, &mut body)?;
    Ok(body)
}

/// An atom inside a parent read whole: its type, its data, and where the data starts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Child<'a> {
    pub kind: [u8; 4],
    pub body: &'a [u8],
    pub at: u64,
}

/// The atoms one after another in `data`, which starts at byte `base` of the file. After an
/// error it yields nothing more.
pub(crate) fn children(data: &[u8], base: u64) -> Children<'_> {
    Children { data, pos: 0, base }
}

pub(crate) struct Children<'a> {
    data: &'a [u8],
    pos: usize,
    base: u64,
}

impl<'a> Iterator for Children<'a> {
    type Item = Result<Child<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.data.get(self.pos..).filter(|rest| !rest.is_empty())?;
        let at = self.base.saturating_add(as_u64(self.pos));
        match child(rest, at) {
            Ok((child, len)) => {
                self.pos = self.pos.saturating_add(len);
                Some(Ok(child))
            }
            Err(e) => {
                self.pos = self.data.len();
                Some(Err(e))
            }
        }
    }
}

/// The atom at the start of `rest` (byte `at` of the file), and how many bytes it takes.
fn child(rest: &[u8], at: u64) -> Result<(Child<'_>, usize), Error> {
    let mut r = Reader::new(rest, at);
    let size = r.u32()?;
    let kind = r.bytes::<4>()?;
    let (size, header_len) = match size {
        0 => {
            return Err(Error::Invalid {
                at,
                what: "an atom running to the end of the file inside another atom",
            });
        }
        1 => (r.u64()?, 16),
        size => (u64::from(size), 8),
    };
    let end = usize::try_from(size)
        .ok()
        .filter(|&end| end >= header_len && end <= rest.len())
        .ok_or(Error::Invalid {
            at,
            what: "an atom smaller than its header or running past its parent",
        })?;
    let child = Child {
        kind,
        body: rest.get(header_len..end).unwrap_or(&[]),
        at: at.saturating_add(as_u64(header_len)),
    };
    Ok((child, end))
}

/// Reads big-endian numbers from an atom's data, saying where in the file a short read ran out.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    base: u64,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], base: u64) -> Self {
        Self { data, pos: 0, base }
    }

    /// The next `N` bytes.
    pub fn bytes<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let end = self.pos.saturating_add(N);
        let slice = self.data.get(self.pos..end).ok_or(Error::Truncated {
            at: self.base.saturating_add(as_u64(self.data.len())),
        })?;
        let mut out = [0; N];
        out.copy_from_slice(slice);
        self.pos = end;
        Ok(out)
    }

    pub fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.bytes()?))
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.bytes()?))
    }

    pub fn i32(&mut self) -> Result<i32, Error> {
        Ok(i32::from_be_bytes(self.bytes()?))
    }

    pub fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_be_bytes(self.bytes()?))
    }

    /// Skips `n` bytes.
    pub fn skip(&mut self, n: usize) -> Result<(), Error> {
        let end = self.pos.saturating_add(n);
        if end > self.data.len() {
            return Err(Error::Truncated {
                at: self.base.saturating_add(as_u64(self.data.len())),
            });
        }
        self.pos = end;
        Ok(())
    }

    /// What's left after what's been read, and where in the file it starts.
    pub fn rest(&self) -> (&'a [u8], u64) {
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        (rest, self.base.saturating_add(as_u64(self.pos)))
    }

    /// The version byte and the three flag bytes that start a full atom.
    pub fn version_and_flags(&mut self) -> Result<(u8, u32), Error> {
        let [version, f0, f1, f2] = self.bytes()?;
        Ok((version, u32::from_be_bytes([0, f0, f1, f2])))
    }
}

/// A length as a `u64`; lengths always fit.
pub(crate) fn as_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
