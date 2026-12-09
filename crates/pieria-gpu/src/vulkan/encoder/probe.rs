//! Whether a device can encode the settings: its Vulkan version and extensions, its encoder's
//! capabilities for the profile (with the high-quality tuning mode where the driver takes it),
//! its picture formats, its queue families and synchronization2.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::{EXTENSIONS, NV12, Profile};
use crate::encode::{EncodeError, EncoderCaps, Plan, Settings, plan};
use crate::names;
use crate::vulkan::{MAX_FORMATS, PhysicalDevice, Vulkan, two_calls};

/// `VK_STD_vulkan_video_codec_h264_encode` 1.0.0, the version of the Vulkan video headers ash's
/// structures follow (`VK_MAKE_VIDEO_STD_VERSION(1, 0, 0)`).
const STD_HEADER_NAME: &str = "VK_STD_vulkan_video_codec_h264_encode";
const STD_HEADER_VERSION: u32 = 1 << 22;

/// A device that takes the settings, and what's needed to open an encoder on it.
pub(super) struct Candidate {
    pub(super) handle: vk::PhysicalDevice,
    pub(super) name: String,
    pub(super) profile: Profile,
    pub(super) plan: Plan,
    pub(super) std_header: vk::ExtensionProperties,
    /// The encode queue's family, then the transfer queue's.
    pub(super) families: (u32, u32),
    pub(super) memory: vk::PhysicalDeviceMemoryProperties,
    /// Whether the driver prefers or requires being told how many pictures are left in a group.
    pub(super) gop_remaining: bool,
}

/// The device numbered `index` as a candidate for `settings`, or why it isn't one.
pub(super) fn candidate(
    vulkan: &Vulkan,
    index: usize,
    settings: &Settings,
) -> Result<Candidate, EncodeError> {
    let refuse = |why: &str| EncodeError::Unsupported(why.to_owned());
    let device = vulkan
        .device(index)
        .ok_or_else(|| refuse("no such device"))?;
    if !encodes_h264(vulkan, index) {
        return Err(refuse("the device doesn't offer H.264 encoding"));
    }
    if device.properties.api_version < vk::API_VERSION_1_3 {
        return Err(refuse("the device is older than Vulkan 1.3"));
    }
    if !synchronization2(vulkan, device) {
        return Err(refuse("the device lacks synchronization2"));
    }
    let tunings = [
        vk::VideoEncodeTuningModeKHR::HIGH_QUALITY,
        vk::VideoEncodeTuningModeKHR::DEFAULT,
    ];
    let mut found = None;
    for tuning in tunings {
        let profile = Profile { tuning };
        if let Some(answer) = capabilities(vulkan, device, profile)? {
            found = Some((profile, answer));
            break;
        }
    }
    let (profile, (caps, std_header, gop_remaining)) =
        found.ok_or_else(|| refuse("the device doesn't encode H.264 High 4:2:0 8-bit"))?;
    if names::text(&std_header.extension_name) != STD_HEADER_NAME
        || std_header.spec_version < STD_HEADER_VERSION
    {
        return Err(refuse(
            "the driver's H.264 header version isn't one Pieria knows",
        ));
    }
    let plan = plan(settings, &caps)?;
    let usages = [
        vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR | vk::ImageUsageFlags::TRANSFER_DST,
        vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR,
    ];
    for usage in usages {
        if !offers_nv12(vulkan, device, profile, usage)? {
            return Err(refuse("the device has no NV12 pictures for encoding"));
        }
    }
    let listed = vulkan
        .queue_families(device)
        .map_err(|e| super::session::failure(e, "vkGetPhysicalDeviceQueueFamilyProperties2"))?;
    let families =
        families(&listed).ok_or_else(|| refuse("the device has no queue that encodes H.264"))?;
    // SAFETY: a physical device of this instance; the call has no other rule.
    let memory = unsafe {
        vulkan
            .instance
            .get_physical_device_memory_properties(device.handle)
    };
    Ok(Candidate {
        handle: device.handle,
        name: names::text(&device.properties.device_name),
        profile,
        plan,
        std_header: vk::ExtensionProperties {
            spec_version: STD_HEADER_VERSION,
            ..std_header
        },
        families,
        memory,
        gop_remaining,
    })
}

/// Whether the device lists the extensions for H.264 encoding and the loader has the video
/// queries.
pub(super) fn encodes_h264(vulkan: &Vulkan, index: usize) -> bool {
    let listed = |device: &PhysicalDevice| {
        EXTENSIONS
            .iter()
            .all(|name| device.has(&name.to_string_lossy()))
    };
    vulkan.video.is_some() && vulkan.device(index).is_some_and(listed)
}

/// Whether the device offers synchronization2.
fn synchronization2(vulkan: &Vulkan, device: &PhysicalDevice) -> bool {
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut vulkan_13);
    // SAFETY: the device is Vulkan 1.3, so vkGetPhysicalDeviceFeatures2 and the chained
    // VkPhysicalDeviceVulkan13Features are valid for it; both have their sType set and live
    // until the call returns.
    unsafe {
        vulkan
            .instance
            .get_physical_device_features2(device.handle, &mut features)
    };
    vulkan_13.synchronization2 == vk::TRUE
}

/// The encoder's capabilities for `profile`, its codec header version and whether it wants to
/// know how many pictures are left in a group; `None` where the driver doesn't take the profile.
fn capabilities(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
) -> Result<Option<(EncoderCaps, vk::ExtensionProperties, bool)>, EncodeError> {
    let Some(video) = &vulkan.video else {
        return Ok(None);
    };
    let mut h264 = vk::VideoEncodeH264CapabilitiesKHR::default();
    let mut encode = vk::VideoEncodeCapabilitiesKHR {
        p_next: ptr::from_mut(&mut h264).cast::<c_void>(),
        ..Default::default()
    };
    let mut caps = vk::VideoCapabilitiesKHR {
        p_next: ptr::from_mut(&mut encode).cast::<c_void>(),
        ..Default::default()
    };
    let get = video.fp().get_physical_device_video_capabilities_khr;
    // SAFETY: the loader has the function (`video` is only there if it has) and the device lists
    // VK_KHR_video_queue, VK_KHR_video_encode_queue and VK_KHR_video_encode_h264, which define
    // every structure here. The profile names one codec operation, one chroma subsampling and
    // one bit depth, and chains the H.264 profile and the usage structure, valid for encoding.
    // `caps` chains the encode and H.264 encode capabilities, as an H.264 encode profile
    // requires (VUID-vkGetPhysicalDeviceVideoCapabilitiesKHR-pVideoProfile-07186 and -07187).
    // All live until the call returns.
    let result = profile.with(|info, _| unsafe { get(device.handle, info, &mut caps) });
    if result != vk::Result::SUCCESS {
        return if super::super::video::NOT_SUPPORTED.contains(&result) {
            Ok(None)
        } else {
            Err(EncodeError::Vulkan(
                "vkGetPhysicalDeviceVideoCapabilitiesKHR",
                result.as_raw(),
            ))
        };
    }
    let answer = EncoderCaps {
        min_extent: [caps.min_coded_extent.width, caps.min_coded_extent.height],
        max_extent: [caps.max_coded_extent.width, caps.max_coded_extent.height],
        picture_granularity: [
            caps.picture_access_granularity.width,
            caps.picture_access_granularity.height,
        ],
        input_granularity: [
            encode.encode_input_picture_granularity.width,
            encode.encode_input_picture_granularity.height,
        ],
        max_dpb_slots: caps.max_dpb_slots,
        max_active_references: caps.max_active_reference_pictures,
        max_p_references: h264.max_p_picture_l0_reference_count,
        bitstream_offset_alignment: caps.min_bitstream_buffer_offset_alignment,
        bitstream_size_alignment: caps.min_bitstream_buffer_size_alignment,
        rate_control_modes: encode.rate_control_modes.as_raw(),
        max_quality_levels: encode.max_quality_levels,
        max_bitrate: encode.max_bitrate,
        feedback_flags: encode.supported_encode_feedback_flags.as_raw(),
        max_level: h264.max_level_idc,
        min_qp: h264.min_qp,
        max_qp: h264.max_qp,
    };
    let gop_remaining = h264.prefers_gop_remaining_frames == vk::TRUE
        || h264.requires_gop_remaining_frames == vk::TRUE;
    Ok(Some((answer, caps.std_header_version, gop_remaining)))
}

/// Whether the driver offers NV12 pictures with optimal tiling for `usage` with `profile`.
fn offers_nv12(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
    usage: vk::ImageUsageFlags,
) -> Result<bool, EncodeError> {
    let Some(video) = &vulkan.video else {
        return Ok(false);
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
            // encode usage of it or a transfer usage. `out` is null or points to `*count`
            // structures with their sType set.
            let result = unsafe { get(device.handle, &info, count, out) };
            if super::super::video::NOT_SUPPORTED.contains(&result) {
                *count = 0;
                return vk::Result::SUCCESS;
            }
            result
        })
    });
    let listed = listed.map_err(|e| match e {
        crate::Failure::Limit(e) => EncodeError::Limit(e),
        crate::Failure::Vulkan(code) => {
            EncodeError::Vulkan("vkGetPhysicalDeviceVideoFormatPropertiesKHR", code)
        }
    })?;
    Ok(listed
        .items
        .iter()
        .any(|f| f.format == NV12 && f.image_tiling == vk::ImageTiling::OPTIMAL))
}

/// One queue family as the device describes it: `queueFlags`, the video codec operations it
/// offers and its number of queues.
pub(super) type Family = (u32, u32, u32);

/// The family to encode on (one with a video encode queue offering H.264 encoding) and the
/// family to copy pictures in on: a transfer-only family where there is one, since copy engines
/// run beside the encoder, else any family that copies, else the encode family itself if it
/// copies. `None` where nothing encodes or nothing copies.
pub(super) fn families(families: &[Family]) -> Option<(u32, u32)> {
    let index = |i: usize| u32::try_from(i).ok();
    let graphics_or_compute = vk::QueueFlags::GRAPHICS.as_raw() | vk::QueueFlags::COMPUTE.as_raw();
    let transfer = vk::QueueFlags::TRANSFER.as_raw();
    let encodes = vk::QueueFlags::VIDEO_ENCODE_KHR.as_raw();
    let h264 = vk::VideoCodecOperationFlagsKHR::ENCODE_H264.as_raw();
    let encode = families
        .iter()
        .position(|&(flags, ops, count)| flags & encodes != 0 && ops & h264 != 0 && count > 0)?;
    let copies = |flags: u32| flags & (transfer | graphics_or_compute) != 0;
    let dedicated = families.iter().position(|&(flags, _, count)| {
        count > 0
            && flags & transfer != 0
            && flags & graphics_or_compute == 0
            && flags & encodes == 0
    });
    let any = families
        .iter()
        .enumerate()
        .position(|(i, &(flags, _, count))| i != encode && count > 0 && copies(flags));
    let own = families
        .get(encode)
        .filter(|&&(flags, ..)| copies(flags))
        .map(|_| encode);
    let copy = dedicated.or(any).or(own)?;
    Some((index(encode)?, index(copy)?))
}

/// Checks the device has every device-level function the encoder calls: ash puts a stub that
/// panics in place of one a driver lacks.
pub(super) fn device_functions(vulkan: &Vulkan, device: &ash::Device) -> Result<(), EncodeError> {
    const FUNCTIONS: [&std::ffi::CStr; 13] = [
        c"vkCreateVideoSessionKHR",
        c"vkDestroyVideoSessionKHR",
        c"vkGetVideoSessionMemoryRequirementsKHR",
        c"vkBindVideoSessionMemoryKHR",
        c"vkCreateVideoSessionParametersKHR",
        c"vkDestroyVideoSessionParametersKHR",
        c"vkCmdBeginVideoCodingKHR",
        c"vkCmdEndVideoCodingKHR",
        c"vkCmdControlVideoCodingKHR",
        c"vkGetEncodedVideoSessionParametersKHR",
        c"vkCmdEncodeVideoKHR",
        c"vkQueueSubmit2",
        c"vkCmdPipelineBarrier2",
    ];
    for name in FUNCTIONS {
        // SAFETY: a device created from this instance and a NUL-terminated name.
        let found = unsafe {
            (vulkan.instance.fp_v1_0().get_device_proc_addr)(device.handle(), name.as_ptr())
        };
        if found.is_none() {
            return Err(EncodeError::Unsupported(format!(
                "the driver lacks {}",
                name.to_string_lossy()
            )));
        }
    }
    Ok(())
}
