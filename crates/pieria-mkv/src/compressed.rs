//! Undoing what a track's content encodings did to its frames and codec private data (RFC 9559,
//! section 5.1.4.1.31): header stripping (algorithm 3) and zlib (algorithm 0). Encrypted tracks
//! and the other algorithms, bzip2 and LZO, which the specification advises against writing,
//! aren't undone.

use pieria_core::{Error, Limits};

use crate::Track;

/// How a track's frames are turned back into what its codec expects.
pub(crate) enum Restore<'a> {
    /// The bytes stripped from the start of each frame put back: none for most tracks.
    Prefix(&'a [u8]),
    /// Each frame decompressed with zlib.
    Zlib,
}

/// How to restore `t`'s frames; None when they can't be: compressed some other way, or
/// encrypted.
pub(crate) fn restore(t: &Track) -> Option<Restore<'_>> {
    if t.encrypted || t.chained_compression {
        return None;
    }
    match &t.compression {
        None => Some(Restore::Prefix(&[])),
        Some(c) if c.scope & 1 == 0 => Some(Restore::Prefix(&[])),
        Some(c) if c.algorithm == 3 => Some(Restore::Prefix(c.settings.as_slice())),
        Some(c) if c.algorithm == 0 => Some(Restore::Zlib),
        Some(_) => None,
    }
}

impl Restore<'_> {
    /// `frame`, which starts at byte `at` of the file, as its codec expects it, within `limits`.
    pub(crate) fn frame(&self, frame: &[u8], at: u64, limits: &Limits) -> Result<Vec<u8>, Error> {
        match self {
            Self::Prefix(prefix) => {
                let mut whole = Vec::with_capacity(prefix.len().saturating_add(frame.len()));
                whole.extend_from_slice(prefix);
                whole.extend_from_slice(frame);
                Ok(whole)
            }
            Self::Zlib => zlib(frame, at, limits),
        }
    }
}

/// `t`'s codec private data, which starts at byte `at`, decompressed if its encodings say it's
/// compressed with zlib (scope 2).
pub(crate) fn codec_private(t: &mut Track, at: u64, limits: &Limits) -> Result<(), Error> {
    let zlib_private = t
        .compression
        .as_ref()
        .is_some_and(|c| c.algorithm == 0 && c.scope & 2 != 0);
    if zlib_private && !t.encrypted && !t.chained_compression && !t.codec_private.is_empty() {
        t.codec_private = zlib(&t.codec_private, at, limits)?;
    }
    Ok(())
}

/// Whether the reader gives `t`'s frames and codec private data as its codec expects them, so
/// they can be stored again uncompressed: nothing encrypted or compressed twice, frames the
/// frame readers restore, and codec private data that's empty, untouched by the compression,
/// or compressed with zlib, the one algorithm the reader undoes in codec private data.
pub fn restored(t: &Track) -> bool {
    let Some(c) = &t.compression else {
        return !t.encrypted && !t.chained_compression;
    };
    let private = c.scope & 2 == 0 || c.algorithm == 0 || t.codec_private.is_empty();
    restore(t).is_some() && private && c.scope & !3 == 0
}

/// The zlib stream `data`, which starts at byte `at` of the file, decompressed, with errors
/// placed in the file. A stream that ends early is invalid rather than truncated: the file
/// around it is whole.
fn zlib(data: &[u8], at: u64, limits: &Limits) -> Result<Vec<u8>, Error> {
    pieria_inflate::zlib(data, limits).map_err(|e| match e {
        Error::Truncated { at: within } => Error::Invalid {
            at: at.saturating_add(within),
            what: "a zlib stream that ends early",
        },
        Error::Invalid { at: within, what } => Error::Invalid {
            at: at.saturating_add(within),
            what,
        },
        Error::Unsupported { at: within, what } => Error::Unsupported {
            at: at.saturating_add(within),
            what,
        },
        Error::TooLarge { at: within, limit } => Error::TooLarge {
            at: at.saturating_add(within),
            limit,
        },
        other => other,
    })
}

#[cfg(test)]
mod tests;
