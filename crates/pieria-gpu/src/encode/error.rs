//! Why encoding stopped.

use std::fmt;

use crate::Status;

/// Why encoding stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// Vulkan can't be used here at all.
    NoVulkan(Status),
    /// The settings can't be encoded by anything: odd sizes, no frames, a QP past 51.
    Invalid(&'static str),
    /// No device takes the settings; why the last one asked didn't.
    Unsupported(String),
    /// A Vulkan call failed: its name and `VkResult`.
    Vulkan(&'static str, i32),
    /// A driver's answer went past Pieria's limits.
    Limit(pieria_core::Error),
    /// The encoder reported a picture failed, with this `VkQueryResultStatusKHR`.
    Status(i64),
    /// What the driver wrote isn't what it was asked for.
    Output(&'static str),
    /// Reading a picture to encode failed.
    Input(std::io::ErrorKind),
    /// Writing the bitstream failed.
    Write(std::io::ErrorKind),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoVulkan(status) => write!(f, "Vulkan can't be used: {status:?}"),
            Self::Invalid(why) => f.write_str(why),
            Self::Unsupported(why) => write!(f, "no GPU can encode this: {why}"),
            Self::Vulkan(call, code) => {
                write!(f, "{call} failed: {}", crate::names::result(*code))
            }
            Self::Limit(_) => f.write_str("a driver's answer goes past Pieria's limits"),
            Self::Status(status) => write!(f, "the GPU failed to encode a picture ({status})"),
            Self::Output(what) => write!(f, "the GPU's bitstream is wrong: {what}"),
            Self::Input(kind) => write!(f, "can't read a picture: {kind}"),
            Self::Write(kind) => write!(f, "can't write the output: {kind}"),
        }
    }
}

impl From<pieria_core::Error> for EncodeError {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}
