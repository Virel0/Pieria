//! The questions Pieria asks libva about each render node, and the answers as plain values.
//!
//! [`Driver`] is answered by libva and, in tests and fuzzing, by made-up answers. Everything in
//! an answer came from a driver, so it's treated as untrusted: the code that turns answers into a
//! [`Capabilities`](crate::Capabilities) report assumes nothing about the values.

use std::fmt;

/// The questions [`report`](crate::report) asks. Devices are the render nodes, numbered from 0
/// in the order of their node numbers.
pub trait Driver {
    /// How many render nodes there are.
    fn device_count(&self) -> usize;
    /// Which node a device is.
    fn node(&self, device: usize) -> NodeAnswer;
    /// The driver that started on the device, or why none did.
    fn initialized(&self, device: usize) -> Result<InitAnswer, Failure>;
    /// The profiles the driver lists (`VAProfile` values).
    fn profiles(&self, device: usize) -> Result<Vec<i32>, Failure>;
    /// What the driver does with `profile` (`VAEntrypoint` values).
    fn entrypoints(&self, device: usize, profile: i32) -> Result<Vec<i32>, Failure>;
    /// The values of the attributes `types` (`VAConfigAttribType` values) for `profile` and
    /// `entrypoint`, one each, in order; `VA_ATTRIB_NOT_SUPPORTED` where the driver has none.
    fn attributes(
        &self,
        device: usize,
        profile: i32,
        entrypoint: i32,
        types: &[i32],
    ) -> Result<Vec<u32>, Failure>;
}

/// A render node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeAnswer {
    /// Its name, such as `renderD128`.
    pub name: String,
    /// Its GPU's place on the PCI bus, as the system names it.
    pub pci_bus: Option<String>,
}

/// A driver that started.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InitAnswer {
    /// The VA-API version libva offers, major and minor.
    pub version: (i32, i32),
    /// The driver's description of itself, if it gave one.
    pub vendor: Option<String>,
}

/// Why a question couldn't be answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The answer would go past Pieria's limits.
    Limit(pieria_core::Error),
    /// The call returned this `VAStatus`.
    Va(i32),
    /// The node couldn't be opened, for this reason.
    Open(std::io::ErrorKind),
    /// libva gave no display for the node.
    NoDisplay,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(_) => f.write_str("a driver's answer goes past Pieria's limits"),
            Self::Va(code) => f.write_str(&crate::names::status(*code)),
            Self::Open(kind) => write!(f, "the node couldn't be opened: {kind}"),
            Self::NoDisplay => f.write_str("libva gave no display for the node"),
        }
    }
}

impl From<pieria_core::Error> for Failure {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}
