//! Writing boxes (atoms), as Apple's QuickTime File Format describes them: a 32-bit size counting
//! the header, a four-character type, then the body. A full box's body starts with a version
//! byte and 24 bits of flags. Only 32-bit sizes are written, so a box can't pass 4 GiB.

use pieria_core::Error;

/// Bytes being written, with the boxes still open patched with their sizes as they close.
#[derive(Debug, Default)]
pub(crate) struct Writer {
    out: Vec<u8>,
}

impl Writer {
    /// A writer with room for `capacity` bytes.
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self::reusing(Vec::new(), capacity)
    }

    /// A writer into `out`, emptied first, with room for `capacity` bytes: a buffer kept from
    /// an earlier write, so its memory is reused.
    pub(crate) fn reusing(mut out: Vec<u8>, capacity: usize) -> Self {
        out.clear();
        out.reserve(capacity);
        Self { out }
    }

    /// What has been written.
    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.out
    }

    /// How many bytes have been written.
    pub(crate) fn len(&self) -> usize {
        self.out.len()
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.out.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.out.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.out.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn bytes(&mut self, data: &[u8]) {
        self.out.extend_from_slice(data);
    }

    pub(crate) fn zeros(&mut self, count: usize) {
        self.out.resize(self.out.len().saturating_add(count), 0);
    }

    /// Writes a box of type `kind` whose body `body` writes.
    pub(crate) fn boxed(
        &mut self,
        kind: &[u8; 4],
        body: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let start = self.out.len();
        self.u32(0);
        self.bytes(kind);
        body(self)?;
        let size = u32::try_from(self.out.len().saturating_sub(start)).map_err(|_| too_large())?;
        self.patch_u32(start, size);
        Ok(())
    }

    /// Writes a full box: `body` after the version and flags.
    pub(crate) fn full(
        &mut self,
        kind: &[u8; 4],
        version: u8,
        flags: u32,
        body: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.boxed(kind, |w| {
            w.u32(u32::from(version) << 24 | flags & 0x00FF_FFFF);
            body(w)
        })
    }

    /// Writes a box whose body is `body` as it is.
    pub(crate) fn raw(&mut self, kind: &[u8; 4], body: &[u8]) -> Result<(), Error> {
        self.boxed(kind, |w| {
            w.bytes(body);
            Ok(())
        })
    }

    /// Overwrites the four bytes at `at`, which were written before.
    pub(crate) fn patch_u32(&mut self, at: usize, value: u32) {
        if let Some(slot) = self
            .out
            .get_mut(at..)
            .and_then(<[u8]>::first_chunk_mut::<4>)
        {
            *slot = value.to_be_bytes();
        }
    }
}

/// The error for anything that would need a box, or an offset into one, past 32 bits.
pub(crate) fn too_large() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a box over 4 GiB, which a 32-bit size can't hold",
    }
}

#[cfg(test)]
mod tests;
