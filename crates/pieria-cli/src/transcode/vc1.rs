//! Where `auto` decodes VC-1 for `pieria transcode`: through NVDEC, the one interface a stream
//! of it was seen to decode exactly through, and only its Advanced profile
//! (docs/decisions/gpu-vc1-decode.md). Vulkan Video has no VC-1, and no VA-API driver was seen
//! to decode it exactly, so none comes before NVDEC.

use pieria_headers::vc1::Profile;

use crate::Failure;
use crate::gpu_decode::nvdec::Api;

/// Why `auto` doesn't take a Simple or Main profile stream where NVDEC is: it starts as the
/// refusal where no interface takes VC-1 does.
pub(crate) const ADVANCED_ONLY: &str = "VC-1 is decoded only with --api vaapi or --api nvdec \
     outside its Advanced profile: auto takes that one alone through NVDEC, which wasn't seen to \
     decode the Simple and Main profiles exactly";

/// The interface `auto` decodes a VC-1 stream of `profile` (the probe's number for it)
/// through: NVDEC, on CUDA's first device, where `nvdec_present` says NVIDIA's libraries load
/// and no `--device` is given (`device`: under `auto` it numbers Vulkan's devices, which says
/// nothing of CUDA's); refused (status 4) there for a profile other than Advanced. Elsewhere
/// `auto` stays, which no interface takes VC-1 for. `nvdec_present` is asked only when the
/// answer depends on it.
pub(crate) fn auto(
    device: Option<usize>,
    profile: Option<u32>,
    nvdec_present: &dyn Fn() -> bool,
) -> Result<Api, Failure> {
    if device.is_some() || !nvdec_present() {
        return Ok(Api::Auto);
    }
    if profile != Some(u32::from(Profile::Advanced.number())) {
        return Err(Failure::new(4, ADVANCED_ONLY));
    }
    Ok(Api::Nvdec)
}

#[cfg(test)]
mod tests;
