//! The output being built, which may never take more memory than the limits allow.
//!
//! It's kept in a buffer of zeros larger than what's written so far, so a match is copied
//! eight bytes at a time, the last eight running past its end into room that's already there,
//! instead of growing a vector byte by byte or calling out to copy a few bytes.

use pieria_core::{Error, Limit, Limits};

use crate::{as_u64, invalid};

/// The room a copy may run past its end.
const SLACK: usize = 8;

/// The decompressed data so far, never allowed to take more than the limit.
pub(crate) struct Output {
    /// Written up to `len`; after it, room, holding zeros or what copies ran past their end.
    buf: Vec<u8>,
    len: usize,
    max: u64,
}

impl Output {
    /// Room for four times `input` to start with, which suits text; more is grown into as
    /// needed.
    pub(crate) fn new(input: usize, limits: &Limits) -> Self {
        let first = as_u64(input).saturating_mul(4).min(limits.max_allocation);
        Self {
            buf: vec![0; usize::try_from(first).unwrap_or(0)],
            len: 0,
            max: limits.max_allocation,
        }
    }

    /// What's been written.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.buf.truncate(self.len);
        self.buf
    }

    /// Writes one byte.
    #[inline]
    pub(crate) fn push(&mut self, byte: u8, at: u64) -> Result<(), Error> {
        if self.len >= self.buf.len() {
            self.reserve(1, at)?;
        }
        if let Some(b) = self.buf.get_mut(self.len) {
            *b = byte;
            self.len += 1;
        }
        Ok(())
    }

    /// Writes `data`.
    pub(crate) fn extend(&mut self, data: &[u8], at: u64) -> Result<(), Error> {
        self.reserve(data.len(), at)?;
        if let Some(room) = self.buf.get_mut(self.len..self.len + data.len()) {
            room.copy_from_slice(data);
            self.len += data.len();
        }
        Ok(())
    }

    /// Room for `n` more bytes.
    #[inline]
    fn reserve(&mut self, n: usize, at: u64) -> Result<(), Error> {
        if self.buf.len() - self.len >= n {
            return Ok(());
        }
        self.grow(n, at)
    }

    /// Room for `n` more bytes, growing by doubling (with some slack) but never past the limit.
    #[cold]
    fn grow(&mut self, n: usize, at: u64) -> Result<(), Error> {
        let too_large = Error::TooLarge {
            at,
            limit: Limit::Allocation,
        };
        let needed = as_u64(self.len).saturating_add(as_u64(n));
        if needed > self.max {
            return Err(too_large);
        }
        let target = as_u64(self.buf.len())
            .saturating_mul(2)
            .max(needed.saturating_add(as_u64(SLACK)))
            .clamp(needed, self.max);
        let target = usize::try_from(target).map_err(|_| too_large.clone())?;
        self.buf
            .try_reserve_exact(target - self.buf.len())
            .map_err(|_| too_large)?;
        self.buf.resize(target, 0);
        Ok(())
    }

    /// Copies `length` bytes from `distance` back, the copy reading what it writes where they
    /// overlap.
    #[inline]
    pub(crate) fn copy(&mut self, distance: usize, length: usize, at: u64) -> Result<(), Error> {
        let from = self
            .len
            .checked_sub(distance)
            .ok_or(invalid(at, "a distance back past the start of the data"))?;
        self.reserve(length, at)?;
        let to = self.len;
        let fits = to + length.next_multiple_of(SLACK) <= self.buf.len();
        if distance >= SLACK && fits {
            // Each eight bytes read end at or before where they're written, so they're final.
            let mut i = 0;
            while i < length {
                let chunk = self
                    .buf
                    .get(from + i..)
                    .and_then(|b| b.first_chunk::<SLACK>())
                    .copied();
                let room = self
                    .buf
                    .get_mut(to + i..)
                    .and_then(|b| b.first_chunk_mut::<SLACK>());
                if let (Some(chunk), Some(room)) = (chunk, room) {
                    *room = chunk;
                }
                i += SLACK;
            }
        } else if distance == 1 {
            let byte = self.buf.get(from).copied().unwrap_or(0);
            if let Some(room) = self.buf.get_mut(to..to + length) {
                room.fill(byte);
            }
        } else {
            for i in 0..length {
                let byte = self.buf.get(from + i).copied().unwrap_or(0);
                if let Some(b) = self.buf.get_mut(to + i) {
                    *b = byte;
                }
            }
        }
        self.len += length;
        Ok(())
    }
}
