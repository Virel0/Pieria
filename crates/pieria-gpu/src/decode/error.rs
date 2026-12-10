//! Why decoding stopped.

use std::fmt;

use crate::Status;

/// Why decoding stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Vulkan can't be used here at all.
    NoVulkan(Status),
    /// The stream needs what the GPU path doesn't decode (a profile, chroma format, bit depth or
    /// coding tool), or no device decodes it: why.
    Unsupported(String),
    /// A Vulkan call failed: its name and `VkResult`.
    Vulkan(&'static str, i32),
    /// The driver reported that it failed to decode a picture: the status its result status
    /// query gave.
    Failed(i32),
    /// The stream or a driver's answer went past Pieria's limits.
    Limit(pieria_core::Error),
    /// The GPU took longer than Pieria waits for one picture.
    Timeout,
    /// Handing a decoded picture on failed.
    Write(std::io::ErrorKind),
    /// A state Pieria's own checks rule out: a bug, named.
    Internal(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoVulkan(status) => write!(f, "Vulkan can't be used: {status:?}"),
            Self::Unsupported(why) => write!(f, "no GPU here decodes this: {why}"),
            Self::Vulkan(call, code) => {
                write!(f, "{call} failed: {}", crate::names::result(*code))
            }
            Self::Failed(status) => {
                write!(f, "the GPU failed to decode a picture (status {status})")
            }
            Self::Limit(_) => f.write_str("the stream goes past Pieria's limits"),
            Self::Timeout => f.write_str("the GPU stopped answering"),
            Self::Write(kind) => write!(f, "can't write the output: {kind}"),
            Self::Internal(what) => write!(f, "the decoder went wrong: {what}"),
        }
    }
}

impl From<pieria_core::Error> for DecodeError {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}

/// An [`DecodeError::Unsupported`] saying `why`.
pub(crate) fn unsupported(why: impl Into<String>) -> DecodeError {
    DecodeError::Unsupported(why.into())
}
