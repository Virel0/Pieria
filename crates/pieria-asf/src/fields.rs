//! Little-endian fields read one after another from bytes held in memory, each error placed at its
//! byte in the file.

use pieria_core::Error;

/// Reads fields from `bytes`, which start at byte `at` of the file.
#[derive(Debug, Clone)]
pub(crate) struct Fields<'a> {
    bytes: &'a [u8],
    at: u64,
}

impl<'a> Fields<'a> {
    /// Fields from `bytes`, found at byte `at` of the file.
    pub(crate) fn new(bytes: &'a [u8], at: u64) -> Self {
        Self { bytes, at }
    }

    /// Where the next field starts in the file.
    pub(crate) fn position(&self) -> u64 {
        self.at
    }

    /// The next `n` bytes.
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (taken, rest) = self.bytes.split_at_checked(n).ok_or(Error::Truncated {
            at: self.at.saturating_add(self.bytes.len() as u64),
        })?;
        self.bytes = rest;
        self.at = self.at.saturating_add(n as u64);
        Ok(taken)
    }

    /// The bytes not read yet.
    pub(crate) fn rest(self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        self.array().map(|[b]| b)
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        self.array().map(u64::from_le_bytes)
    }

    /// The next `n` bytes as UTF-16LE text, up to its first zero character.
    pub(crate) fn text(&mut self, n: usize) -> Result<String, Error> {
        let (units, _) = self.take(n)?.as_chunks();
        let units = units
            .iter()
            .map(|&unit| u16::from_le_bytes(unit))
            .take_while(|&unit| unit != 0);
        Ok(char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect())
    }
}
