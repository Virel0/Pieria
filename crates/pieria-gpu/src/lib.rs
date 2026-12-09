//! The GPUs Pieria can use: [`capabilities`] asks the system's Vulkan loader for each device and
//! the video codec operations its driver offers (profiles, picture sizes, reference pictures,
//! picture formats, and an encoder's rate control), without creating a device or doing any work
//! on a GPU.
//!
//! The Vulkan library is loaded when [`capabilities`] runs, not linked, so Pieria runs on a
//! machine without one and says so ([`Status::NoLibrary`]). Everything a driver answers is
//! treated as untrusted input: counts are bounded by [`Limits`] before anything is allocated,
//! and any value gets a name or its number, never a panic. The calls into Vulkan are kept in one
//! module behind the safe [`Driver`] questions, which tests and fuzzing answer with made-up
//! values.
//!
//! [`encode`] plans encoding on a GPU from a driver's answers, a segment at a time, and checks
//! what the driver writes.

#![deny(unsafe_code)]

mod driver;
pub mod encode;
mod names;
mod query;
mod report;
#[allow(unsafe_code)]
mod vulkan;

use pieria_core::Limits;

pub use driver::{
    BIT_DEPTHS, CHROMA, CapsAnswer, Codec, DeviceAnswer, Driver, DriverAnswer, EncodeAnswer,
    Failure, Formats, ProfileQuery, Usage,
};
pub use query::report;
pub use report::{Capabilities, Device, DriverInfo, Encode, Operation, Profile, SCHEMA, Status};

/// Asks the system's Vulkan loader for every device and its video codec operations, within
/// `limits`.
pub fn capabilities(limits: &Limits) -> Capabilities {
    let answer = |vulkan, detail: Option<String>, loader: Option<u32>| Capabilities {
        schema: SCHEMA,
        vulkan,
        detail,
        loader_version: loader.map(names::api_version),
        devices: Vec::new(),
    };
    match vulkan::open(limits) {
        vulkan::Opened::NoLibrary => answer(Status::NoLibrary, None, None),
        vulkan::Opened::LoaderTooOld => answer(Status::LoaderTooOld, None, None),
        vulkan::Opened::NoDriver(loader, code) => {
            answer(Status::NoDriver, Some(names::result(code)), loader)
        }
        vulkan::Opened::Failed(loader, e) => {
            answer(Status::Failed, Some(e.to_string()), Some(loader))
        }
        vulkan::Opened::Ready(vulkan) => {
            let devices = report(&*vulkan);
            let status = if devices.is_empty() {
                Status::NoDevices
            } else {
                Status::Available
            };
            let detail = vulkan.devices_cut().then(|| {
                format!(
                    "more than {} devices; the rest were left out",
                    vulkan::MAX_DEVICES
                )
            });
            Capabilities {
                devices,
                ..answer(status, detail, Some(vulkan.loader_version()))
            }
        }
    }
}
