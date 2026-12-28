//! Files cut short: a download that stopped, or a recording that was interrupted. Their frames
//! are whole up to a point, and then the file ends inside one.

use pieria_core::{Error, Source};

use crate::Matroska;

/// The most of a file's end that a cut can leave unread, more than one frame takes. An element
/// that claims to end past the file from further back is damage, with frames after it.
pub(crate) const TAIL: u64 = 16 * 1024 * 1024;

impl Matroska {
    /// Where the file ends, if reading its frames `ended` as it does in a file cut short: at the
    /// file's end, where the segment runs on past it or doesn't say how long it is. In a whole
    /// file the same error is damage, and frames may follow it.
    pub fn cut_short<S: Source + ?Sized>(
        &self,
        source: &S,
        ended: &Result<(), Error>,
    ) -> Option<u64> {
        let size = source.size()?;
        let cut = match ended {
            // Between two clusters.
            Ok(()) => self.segment_end.is_some_and(|end| end > size),
            Err(Error::Truncated { at }) => {
                *at >= size && self.segment_end.is_none_or(|end| end > size)
            }
            Err(_) => false,
        };
        cut.then_some(size)
    }
}

#[cfg(test)]
mod tests;
