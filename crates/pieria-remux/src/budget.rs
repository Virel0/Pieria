//! A cap on the bytes a copy takes from a file whose index says where its frames are (MP4's
//! sample tables and fragments, AVI's index): no more than the file holds. A well-formed file's
//! frames don't overlap, so they never hold more; an index pointing many entries at the same
//! bytes would otherwise make a small file copy into an output many times its size
//! (`docs/decisions/matroska-copy.md`). A Matroska file stores each block once, so its blocks
//! aren't counted.

use std::ops::ControlFlow;

use pieria_core::{Error, Source};

use crate::{File, Packet};

/// The bytes a copy may still take from its file's frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    /// None where the file's size isn't known.
    left: Option<u64>,
}

impl Budget {
    /// As many bytes as `source` holds.
    pub(crate) fn of<S: Source + ?Sized>(source: &S) -> Self {
        Self {
            left: source.size(),
        }
    }

    /// Takes the `len` bytes of a frame at byte `at`, or refuses the file if that's more than
    /// it holds in all.
    pub(crate) fn take(&mut self, len: u64, at: u64) -> Result<(), Error> {
        let Some(left) = self.left.as_mut() else {
            return Ok(());
        };
        *left = left.checked_sub(len).ok_or(Error::Invalid {
            at,
            what: "frames that together hold more bytes than the file: an index that overlaps",
        })?;
        Ok(())
    }
}

/// `each`, refusing an MP4 or AVI file once its frames hold more bytes than it does
/// ([`Budget`]).
pub(crate) fn counted_against<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    mut each: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> impl FnMut(Packet) -> Result<ControlFlow<()>, Error> {
    let mut budget = Budget::of(source);
    let indexed = !matches!(file, File::Matroska(_));
    move |packet: Packet| {
        if indexed {
            budget.take(u64::try_from(packet.data.len()).unwrap_or(u64::MAX), 0)?;
        }
        each(packet)
    }
}

#[cfg(test)]
mod tests;
