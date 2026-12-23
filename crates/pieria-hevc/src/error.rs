//! Why decoding stopped, and the mark of a damaged slice segment.

use std::fmt;

/// Slice data that breaks H.265's rules: the slice segment stops there, and what the picture's
/// segments didn't decode is concealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Corrupt;

/// Why decoding stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The stream needs what the decoder doesn't do (a profile, chroma format, bit depth or
    /// coding tool), or goes past Pieria's limits: `Error::Unsupported` names what, and
    /// `Error::TooLarge` the limit.
    Stream(pieria_core::Error),
    /// Handing a decoded picture on failed.
    Write(std::io::ErrorKind),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stream(e) => e.fmt(f),
            Self::Write(kind) => write!(f, "can't write the output: {kind}"),
        }
    }
}

impl std::error::Error for DecodeError {}

impl From<pieria_core::Error> for DecodeError {
    fn from(e: pieria_core::Error) -> Self {
        Self::Stream(e)
    }
}

/// A [`DecodeError`] for something the decoder doesn't do.
pub(crate) fn unsupported(what: &'static str) -> DecodeError {
    DecodeError::Stream(pieria_core::Error::Unsupported { at: 0, what })
}
