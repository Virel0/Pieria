//! Why decoding stopped.

use std::fmt;

/// Why decoding through VA-API stopped. Messages name calls, statuses and rules, never picture
/// data or anything from the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
    /// libva can't be loaded here, or lacks a function Pieria calls.
    NoLibrary,
    /// The stream needs what the VA-API path doesn't decode (a profile, chroma format, bit depth
    /// or coding tool), or no render node's driver decodes it: why.
    Unsupported(String),
    /// A libva call failed: its name and `VAStatus`.
    Va(&'static str, i32),
    /// The driver answered something Pieria doesn't accept: this.
    Driver(&'static str),
    /// The stream or a driver's answer went past Pieria's limits.
    Limit(pieria_core::Error),
    /// The stream breaks a rule its headers must keep, and can't be gone on with (MPEG-2's).
    Stream(pieria_core::Error),
    /// Handing a decoded picture on failed.
    Write(std::io::ErrorKind),
    /// A state Pieria's own checks rule out: a bug, named.
    Internal(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLibrary => f.write_str("libva can't be loaded"),
            Self::Unsupported(why) => write!(f, "no GPU here decodes this through VA-API: {why}"),
            Self::Va(call, status) => {
                write!(f, "{call} failed: {}", crate::names::status(*status))
            }
            Self::Driver(what) => write!(f, "the VA-API driver answered {what}"),
            Self::Limit(_) => f.write_str("the stream goes past Pieria's limits"),
            Self::Stream(e) => write!(f, "{e}"),
            Self::Write(kind) => write!(f, "can't write the output: {kind}"),
            Self::Internal(what) => write!(f, "the decoder went wrong: {what}"),
        }
    }
}

impl std::error::Error for DecodeError {}

impl From<pieria_core::Error> for DecodeError {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}

impl From<pieria_gpu::decode::DecodeError> for DecodeError {
    /// The front ends' errors: the stream needs what no GPU path decodes, or goes past the
    /// limits. They raise no others.
    fn from(e: pieria_gpu::decode::DecodeError) -> Self {
        use pieria_gpu::decode::DecodeError as Front;
        match e {
            Front::Unsupported(why) => Self::Unsupported(why),
            Front::Limit(e) => Self::Limit(e),
            Front::Write(kind) => Self::Write(kind),
            _ => Self::Internal("a stream front end failed as a GPU would"),
        }
    }
}

/// A [`DecodeError::Unsupported`] saying `why`.
pub(crate) fn unsupported(why: impl Into<String>) -> DecodeError {
    DecodeError::Unsupported(why.into())
}
