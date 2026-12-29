//! Why decoding stopped.

use std::fmt;

/// Why decoding stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The stream needs what the decoder doesn't do (a later version of the format), or goes past Pieria's
    /// limits: `Error::Unsupported` names what, and `Error::TooLarge` the limit.
    Stream(pieria_core::Error),
    /// Handing a decoded frame on failed.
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
