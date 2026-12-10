//! `pieria gpu`: the GPUs Pieria could use through Vulkan, and each one's video codec
//! operations, as one line of JSON in the shape of [`pieria_gpu::Capabilities`], with one more
//! field, `vaapi`: the render nodes Pieria could use through VA-API and what each driver offers,
//! in the shape of [`pieria_vaapi::Capabilities`].
//!
//! The report is printed whatever Vulkan and libva answered, so a host can always read why. The
//! exit status says whether there is anything to use: 0 when the Vulkan loader listed a device
//! (with or without video) or a VA-API driver started; otherwise, as Vulkan answered, 4 when
//! there is no Vulkan library, no driver or no device, and 5 when a driver's answer went past
//! Pieria's limits or a call failed. It creates no device or decoder and does no work on a GPU.

use pieria_core::Limits;
use pieria_gpu::{Capabilities, Status};
use serde::Serialize;

use crate::{Failure, print_json};

/// The report printed: Vulkan's, and VA-API's beside it.
#[derive(Serialize)]
pub(crate) struct Report<'a> {
    #[serde(flatten)]
    pub(crate) vulkan: &'a Capabilities,
    pub(crate) vaapi: &'a pieria_vaapi::Capabilities,
}

/// Describes this machine's GPUs and prints the report.
pub(crate) fn run() -> Result<(), Failure> {
    let vulkan = pieria_gpu::capabilities(&Limits::default());
    let vaapi = pieria_vaapi::capabilities();
    print_json(&Report {
        vulkan: &vulkan,
        vaapi: &vaapi,
    })?;
    if vaapi.status == pieria_vaapi::Status::Available {
        return Ok(());
    }
    match outcome(vulkan.vulkan) {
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
