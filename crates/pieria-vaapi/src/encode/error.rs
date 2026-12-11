//! Why encoding stopped.

use std::fmt;

/// Why encoding through VA-API stopped. Messages name calls, statuses and rules, never picture
/// data or anything from the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncodeError {
    /// libva can't be loaded here, or lacks a function Pieria calls.
    NoLibrary,
    /// The settings can't be encoded by anything: odd sizes, no frames, a QP out of range.
    Invalid(&'static str),
    /// No render node's driver takes the settings: why the most telling one didn't.
    Unsupported(String),
    /// A libva call failed: its name and `VAStatus`.
    Va(&'static str, i32),
    /// The driver answered something Pieria doesn't accept: this.
    Driver(&'static str),
    /// A size went past Pieria's limits.
    Limit(pieria_core::Error),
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
            Self::NoLibrary => f.write_str("libva can't be loaded"),
            Self::Invalid(why) => f.write_str(why),
            Self::Unsupported(why) => write!(f, "no GPU here encodes this through VA-API: {why}"),
            Self::Va(call, status) => {
                write!(f, "{call} failed: {}", crate::names::status(*status))
            }
            Self::Driver(what) => write!(f, "the VA-API driver answered {what}"),
            Self::Limit(_) => f.write_str("the encoder's buffers go past Pieria's limits"),
            Self::Output(what) => write!(f, "the GPU's bitstream is wrong: {what}"),
            Self::Input(kind) => write!(f, "can't read a picture: {kind}"),
            Self::Write(kind) => write!(f, "can't write the output: {kind}"),
        }
    }
}

impl std::error::Error for EncodeError {}

impl From<pieria_core::Error> for EncodeError {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}

/// An [`EncodeError::Unsupported`] saying `why`.
pub(crate) fn unsupported(why: impl Into<String>) -> EncodeError {
    EncodeError::Unsupported(why.into())
}
