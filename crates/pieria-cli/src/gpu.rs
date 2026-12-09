//! `pieria gpu`: the GPUs Pieria could use through Vulkan, and each one's video codec
//! operations, as one line of JSON in the shape of [`pieria_gpu::Capabilities`].
//!
//! The report is printed whatever Vulkan answered, so a host can always read why. The exit
//! status says whether there is anything to use: 0 when the loader listed a device (with or
//! without video), 4 when there is no Vulkan library, no driver or no device, and 5 when a
//! driver's answer went past Pieria's limits or a call failed. It creates no device and does no
//! work on a GPU.

use pieria_core::Limits;
use pieria_gpu::Status;

use crate::{Failure, print_json};

/// Describes this machine's GPUs and prints the report.
pub(crate) fn run() -> Result<(), Failure> {
    let report = pieria_gpu::capabilities(&Limits::default());
    print_json(&report)?;
    match outcome(report.vulkan) {
        None => Ok(()),
        Some((code, message)) => Err(Failure::new(code, message)),
    }
}

/// The exit status and message for a report that isn't [`Status::Available`].
fn outcome(status: Status) -> Option<(u8, &'static str)> {
    match status {
        Status::Available => None,
        Status::NoLibrary => Some((4, "no Vulkan library is installed")),
        Status::LoaderTooOld => Some((4, "the Vulkan library offers only Vulkan 1.0")),
        Status::NoDriver => Some((4, "no Vulkan driver would start")),
        Status::NoDevices => Some((4, "Vulkan lists no device")),
        Status::Failed => Some((5, "a Vulkan driver's answer couldn't be read")),
    }
}

#[cfg(test)]
mod tests;
