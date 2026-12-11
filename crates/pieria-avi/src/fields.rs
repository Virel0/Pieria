//! Little-endian fields read one after another from bytes held in memory, as RIFF stores them,
//! each error placed at its byte in the file.

use pieria_core::Error;

/// Reads fields from `bytes`, which start at byte `at` of the file.
pub(crate) struct Fields<'a> {
    bytes: &'a [u8],
    read: usize,
    at: u64,
}

impl<'a> Fields<'a> {
    /// Fields from `bytes`, found at byte `at` of the file.
    pub(crate) fn new(bytes: &'a [u8], at: u64) -> Self {
        Self { bytes, read: 0, at }
    }

    /// Where the next field starts in the file.
    pub(crate) fn position(&self) -> u64 {
        self.at.saturating_add(self.read as u64)
    }

    /// The next `n` bytes.
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.read.checked_add(n);
        let taken = end.and_then(|end| self.bytes.get(self.read..end));
        match (taken, end) {
            (Some(t), Some(end)) => {
                self.read = end;
                Ok(t)
            }
            _ => Err(Error::Truncated {
                at: self.at.saturating_add(self.bytes.len() as u64),
            }),
        }
    }

    /// The bytes not read yet.
    pub(crate) fn rest(&mut self) -> &'a [u8] {
        let rest = self.bytes.get(self.read..).unwrap_or_default();
        self.read = self.bytes.len();
        rest
    }

    /// Whether every byte has been read.
    pub(crate) fn is_empty(&self) -> bool {
        self.read >= self.bytes.len()
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn i16(&mut self) -> Result<i16, Error> {
        self.array().map(i16::from_le_bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn i32(&mut self) -> Result<i32, Error> {
        self.array().map(i32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        self.array().map(u64::from_le_bytes)
    }
}
