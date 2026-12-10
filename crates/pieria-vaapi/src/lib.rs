//! Video on AMD and Intel GPUs through VA-API, beside Vulkan Video in `pieria-gpu`, for the GPUs
//! whose drivers don't offer Vulkan Video by default (`docs/decisions/gpu-vaapi.md`).
//!
//! [`capabilities`] loads libva at run time (`libva.so.2` and `libva-drm.so.2`), so Pieria runs
//! on machines without it and says so ([`Status::NoLibrary`]). It opens each DRM render node
//! (`/dev/dri/renderD128` and up), starts libva's driver on it, and lists the profiles the
//! driver offers, what it does with each (decoding, encoding, video processing), and for
//! decoding the picture formats and largest picture it takes. It creates no decoder and does no
//! work on a GPU.
//!
//! The calls into libva are in one module, `sys`, each `unsafe` block saying what makes it sound;
//! the structures they take are translated by hand from libva's headers in `ffi`, their layout
//! checked at build time. The report is built through the safe [`Driver`] questions, which tests
//! and fuzzing answer with made-up values, and everything a driver answers is bounded and
//! checked as a file would be.

#![deny(unsafe_code)]

mod driver;
pub mod encode;
#[allow(
    dead_code,
    reason = "the declarations mirror libva's: constants are there to name its values"
)]
mod ffi;
mod names;
mod nodes;
mod query;
mod report;
#[allow(unsafe_code)]
mod sys;

pub use driver::{Driver, Failure, InitAnswer, NodeAnswer};
pub use nodes::MAX_NODES;
pub use query::{MAX_ENTRYPOINTS, MAX_PROFILES, MAX_VENDOR, report};
pub use report::{Capabilities, Decode, Device, DeviceStatus, Profile, Status};

/// Loads libva and asks each render node's driver what it offers.
pub fn capabilities() -> Capabilities {
    let answer = |status, detail: Option<&str>| Capabilities {
        status,
        detail: detail.map(str::to_owned),
        devices: Vec::new(),
    };
    let va = match sys::Libva::load() {
        Ok(va) => va,
        Err(sys::LoadError::NoLibrary) => return answer(Status::NoLibrary, None),
        Err(sys::LoadError::Missing) => {
            return answer(
                Status::NoLibrary,
                Some("libva lacks a function Pieria calls"),
            );
        }
    };
    let (nodes, cut) = nodes::list();
    if nodes.is_empty() {
        return answer(Status::NoDevices, None);
    }
    let system = sys::System::open(&va, nodes);
    let devices = report(&system);
    let started = devices.iter().any(|d| d.status == DeviceStatus::Available);
    let detail = cut.then(|| format!("more than {MAX_NODES} render nodes; the rest were left out"));
    Capabilities {
        status: if started {
            Status::Available
        } else {
            Status::NoDriver
        },
        detail,
        devices,
    }
}
