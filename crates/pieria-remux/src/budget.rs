//! A cap on what a copy takes from a file whose index says where its frames are (MP4's sample
//! tables and fragments, AVI's index): no more bytes than the file holds, and no more frames
//! than it has bytes. A well-formed file's frames don't overlap and each takes at least a byte,
//! so they never come to more; an index pointing many entries at the same bytes, or listing
//! millions of empty samples in a few bytes, would otherwise make a small file copy into an
//! output many times its size (`docs/decisions/matroska-copy.md`). The bytes counted are the
//! ones read from the file, before a copy rewrites a frame (AVI's Annex B start codes become
//! longer lengths). A Matroska file stores each block once, so its blocks aren't counted.

use pieria_core::{Error, Source};

/// What a copy may still take from its file's frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    /// Bytes, and frames; None where the file's size isn't known.
    left: Option<(u64, u64)>,
}

impl Budget {
    /// As many bytes, and frames, as `source` holds bytes.
    pub(crate) fn of<S: Source + ?Sized>(source: &S) -> Self {
        Self {
            left: source.size().map(|size| (size, size)),
        }
    }

    /// Takes a frame of `len` bytes read from byte `at`, or refuses the file if the frames so
    /// far hold more bytes than it does, or outnumber them.
    pub(crate) fn take(&mut self, len: u64, at: u64) -> Result<(), Error> {
        let Some((bytes, frames)) = self.left.as_mut() else {
            return Ok(());
        };
        *bytes = bytes.checked_sub(len).ok_or(Error::Invalid {
            at,
            what: "frames that together hold more bytes than the file: an index that overlaps",
        })?;
        *frames = frames.checked_sub(1).ok_or(Error::Invalid {
            at,
            what: "more frames than the file has bytes: an index of empty frames",
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
