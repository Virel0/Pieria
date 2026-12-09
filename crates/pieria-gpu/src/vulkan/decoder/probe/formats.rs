//! Whether a driver offers the picture format a profile decodes into (NV12 or P010), and for
//! which uses.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::super::Profile;
use crate::decode::DecodeError;
use crate::vulkan::{MAX_FORMATS, PhysicalDevice, Vulkan, two_calls};

/// Checks the driver offers the profile's picture format (NV12 or P010) with optimal tiling for
/// the decoder, and lets the pictures decoded into be copied from; says whether DPB pictures may
/// also be copied into, to fill frames inferred for gaps.
pub(super) fn check_formats(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
    coincide: bool,
) -> Result<bool, DecodeError> {
    let dpb = vk::ImageUsageFlags::VIDEO_DECODE_DPB_KHR;
    let dst = vk::ImageUsageFlags::VIDEO_DECODE_DST_KHR;
    let (references, output) = if coincide {
        (dpb | dst, dpb | dst)
    } else {
        (dpb, dst)
    };
    let refuse = |why: &str| Err(DecodeError::Unsupported(why.to_owned()));
    let Some(dpb_usages) = picture_usages(vulkan, device, profile, references)? else {
        return refuse("the device has no reference pictures of the stream's format");
    };
    let Some(output_usages) = picture_usages(vulkan, device, profile, output)? else {
        return refuse("the device has no pictures of the stream's format to decode into");
    };
    let source = vk::ImageUsageFlags::TRANSFER_SRC;
    let both = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
    let allows = |listed: vk::ImageUsageFlags, video, extra| {
        listed.contains(extra) || takes_usage(vulkan, device, profile, video | extra)
    };
    if !allows(output_usages, output, source) {
        return refuse("the driver doesn't let decoded pictures be copied out");
    }
    Ok(allows(dpb_usages, references, both))
}

/// Whether the driver takes a picture image with optimal tiling for `usage` with `profile`, as
/// `vkGetPhysicalDeviceImageFormatProperties2` answers: a driver may list only the video
/// usages for a video format and still take others beside them.
fn takes_usage(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
    usage: vk::ImageUsageFlags,
) -> bool {
    profile.with(|_, list| {
        let info = vk::PhysicalDeviceImageFormatInfo2 {
            p_next: ptr::from_ref(list).cast::<c_void>(),
            format: profile.picture_format(),
            ty: vk::ImageType::TYPE_2D,
            tiling: vk::ImageTiling::OPTIMAL,
            usage,
            ..Default::default()
        };
        let mut properties = vk::ImageFormatProperties2::default();
        // SAFETY: the device is Vulkan 1.3, so vkGetPhysicalDeviceImageFormatProperties2 is
        // valid for it; the profile list it chains is defined by VK_KHR_video_queue, which the
        // device lists, and names the decoder's one profile; every structure has its sType set
        // and lives until the call returns.
        let result = unsafe {
            vulkan
                .instance
                .get_physical_device_image_format_properties2(device.handle, &info, &mut properties)
        };
        result.is_ok()
    })
}

/// The image usages the driver allows for the profile's picture format with optimal tiling for
/// `usage` with `profile`, or None where it doesn't offer that format.
fn picture_usages(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
    usage: vk::ImageUsageFlags,
) -> Result<Option<vk::ImageUsageFlags>, DecodeError> {
    let Some(video) = &vulkan.video else {
        return Ok(None);
    };
    let get = video.fp().get_physical_device_video_format_properties_khr;
    let listed = profile.with(|_, list| {
        let info = vk::PhysicalDeviceVideoFormatInfoKHR {
            p_next: ptr::from_ref(list).cast::<c_void>(),
            image_usage: usage,
            ..Default::default()
        };
        let blank = vk::VideoFormatPropertiesKHR::default();
        two_calls(&vulkan.limits, MAX_FORMATS, blank, |count, out| {
            // SAFETY: the function, device and profile are valid, as for the capabilities
            // query; the list holds the one profile and every usage asked for is a video
            // decode usage of it. `out` is null or points to `*count` structures with their
            // sType set.
            let result = unsafe { get(device.handle, &info, count, out) };
            if crate::vulkan::video::NOT_SUPPORTED.contains(&result) {
                *count = 0;
                return vk::Result::SUCCESS;
            }
            result
        })
    });
    let listed = listed.map_err(|e| match e {
        crate::Failure::Limit(e) => DecodeError::Limit(e),
        crate::Failure::Vulkan(code) => {
            DecodeError::Vulkan("vkGetPhysicalDeviceVideoFormatPropertiesKHR", code)
        }
    })?;
    Ok(listed
        .items
        .iter()
        .find(|f| {
            f.format == profile.picture_format() && f.image_tiling == vk::ImageTiling::OPTIMAL
        })
        .map(|f| f.image_usage_flags))
}
