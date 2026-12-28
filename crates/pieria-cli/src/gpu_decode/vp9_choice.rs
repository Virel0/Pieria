//! Where `auto` decodes VP9: only through a driver every frame of the test streams was seen to
//! decode exactly through, as ffmpeg's software decoder does (docs/decisions/gpu-vp9-decode.md):
//! NVIDIA's Vulkan Video driver first, as Vulkan Video comes first for the other codecs, then
//! Intel's VA-API driver (iHD). Intel's Vulkan driver offers VP9 only behind a debug switch and
//! AMD's not at all, and AMD's VA-API driver wasn't checked, so none of those is ever chosen:
//! where nothing else is here, the processor decodes it (docs/decisions/vp9-cpu-path.md).

use std::sync::OnceLock;

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_vaapi::DeviceStatus;

use super::nvdec::Api;
use crate::Failure;

/// NVIDIA's own Vulkan driver, as `pieria gpu` names it from `VkDriverId`: Mesa's NVK, on the
/// same GPUs, wasn't checked.
const NVIDIA_DRIVER: &str = "nvidia-proprietary";

/// How Intel's VA-API media driver describes itself (`vaQueryVendorString`), version after.
pub(crate) const INTEL_IHD: &str = "Intel iHD driver";

/// Why `auto` doesn't decode a VP9 stream on the device named.
pub(crate) const UNCHOSEN: &str = "auto decodes VP9 only through NVIDIA's Vulkan Video driver or \
     Intel's VA-API driver (iHD), the drivers seen to decode it exactly, and neither is here: name \
     an interface with --api";

/// Why `auto` doesn't process a VP9 stream's pictures here: only Vulkan Video's decoders do.
pub(crate) const UNPROCESSED: &str = "auto processes VP9 pictures only on a GPU whose Vulkan \
     Video driver is NVIDIA's, the one seen to decode it exactly, and none is here: name one with \
     --api vulkan";

/// The interface and device `auto` decodes VP9 through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// Vulkan Video on the device of that number, as `pieria gpu` lists them.
    Vulkan(usize),
    /// VA-API on the render node of that number, as `pieria gpu` lists them.
    Vaapi(usize),
}

/// Where `auto` decodes VP9: Vulkan Video on the first Vulkan device `exact_vulkan` lists, or
/// on the one `--device` numbers (`device`) if it's listed; else, with no `--device`, VA-API on
/// the first render node `exact_vaapi` lists; refused (status 4) where neither has one. Each
/// says, device by device in `pieria gpu`'s order, whether VP9 was seen to decode exactly there
/// ([`exact_vulkan`], [`exact_vaapi`]); each is asked only when the answer depends on it.
pub(crate) fn route(
    device: Option<usize>,
    exact_vulkan: &dyn Fn() -> Vec<bool>,
    exact_vaapi: &dyn Fn() -> Vec<bool>,
) -> Result<Route, Failure> {
    if let Some(index) = vulkan_device(device, &exact_vulkan()) {
        return Ok(Route::Vulkan(index));
    }
    if device.is_some() {
        // `--device` numbers Vulkan's devices.
        return Err(Failure::new(4, UNCHOSEN));
    }
    first(&exact_vaapi())
        .map(Route::Vaapi)
        .ok_or_else(|| Failure::new(4, UNCHOSEN))
}

/// Where `auto` with no `--device` decodes VP9 on this machine ([`route`]); none where the
/// processor does, no GPU here being one it was seen to decode exactly on. The drivers are asked
/// once, as each asking starts them.
pub(crate) fn here(limits: &Limits) -> Option<Route> {
    static HERE: OnceLock<Option<Route>> = OnceLock::new();
    *HERE.get_or_init(|| route(None, &|| exact_vulkan(limits), &exact_vaapi).ok())
}

/// The Vulkan device a stream is decoded on where pictures are processed, which only Vulkan
/// Video's decoders do, so that `asked` (`--api`) gives way to `api` Vulkan: for VP9 under
/// `auto`, a device [`exact_vulkan`] lists, as [`route`] picks one, else refused (status 4);
/// otherwise `device` as given.
pub(crate) fn processed_device(
    (asked, api): (Api, Api),
    codec: Codec,
    device: Option<usize>,
    exact_vulkan: &dyn Fn() -> Vec<bool>,
) -> Result<Option<usize>, Failure> {
    if (asked, api, codec) != (Api::Auto, Api::Vulkan, Codec::Vp9) {
        return Ok(device);
    }
    vulkan_device(device, &exact_vulkan())
        .map(Some)
        .ok_or_else(|| Failure::new(4, UNPROCESSED))
}

/// The device `transcode` decodes `codec` on through `api`, settled for `asked` (`--api`):
/// [`processed_device`]'s, or for VP9 that `auto` has VA-API process the render node [`here`]
/// names, as another driver may decode it too.
pub(crate) fn settled_device(
    (asked, api): (Api, Api),
    codec: Codec,
    device: Option<usize>,
    limits: &Limits,
) -> Result<Option<usize>, Failure> {
    if (asked, api, codec) == (Api::Auto, Api::Vaapi, Codec::Vp9)
        && let Some(Route::Vaapi(node)) = here(limits)
    {
        return Ok(Some(node));
    }
    processed_device((asked, api), codec, device, &|| exact_vulkan(limits))
}

/// The device `device` numbers if `exact` lists it, or with none the first `exact` lists.
fn vulkan_device(device: Option<usize>, exact: &[bool]) -> Option<usize> {
    match device {
        Some(index) => exact.get(index).is_some_and(|&e| e).then_some(index),
        None => first(exact),
    }
}

fn first(exact: &[bool]) -> Option<usize> {
    exact.iter().position(|&e| e)
}

/// Whether `auto` may decode VP9 on each Vulkan device, in `pieria gpu`'s order: one whose
/// driver is NVIDIA's own and offers VP9's decoding with its extension and some profile.
pub(crate) fn exact_vulkan(limits: &Limits) -> Vec<bool> {
    let devices = pieria_gpu::capabilities(limits).devices;
    devices.iter().map(vulkan_exact).collect()
}

/// Whether `auto` may decode VP9 on each render node, in `pieria gpu`'s order: one whose
/// driver started, is Intel's iHD, and lists decoding for a VP9 profile.
pub(crate) fn exact_vaapi() -> Vec<bool> {
    let devices = pieria_vaapi::capabilities().devices;
    devices.iter().map(vaapi_exact).collect()
}

/// Whether Vulkan device `d` is one `auto` may decode VP9 on.
pub(crate) fn vulkan_exact(d: &pieria_gpu::Device) -> bool {
    d.driver.as_ref().is_some_and(|v| v.id == NVIDIA_DRIVER)
        && d.video
            .iter()
            .any(|o| o.operation == "decode-vp9" && o.extension && !o.profiles.is_empty())
}

/// Whether render node `d` is one `auto` may decode VP9 on.
pub(crate) fn vaapi_exact(d: &pieria_vaapi::Device) -> bool {
    d.status == DeviceStatus::Available
        && d.vendor
            .as_deref()
            .is_some_and(|v| v.starts_with(INTEL_IHD))
        && d.profiles
            .iter()
            .any(|p| p.profile.starts_with("vp9-") && p.decode.is_some())
}

#[cfg(test)]
mod tests;
