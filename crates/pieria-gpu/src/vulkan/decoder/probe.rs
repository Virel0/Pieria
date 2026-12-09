//! Whether a device can decode a stream's format: its Vulkan version, extensions and features,
//! its decoder's capabilities for the stream's profile and picture layout, its picture formats,
//! and a queue that decodes beside one that copies pictures out.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::parameter_sets::std_level;
use super::{EXTENSIONS, NV12, Profile};
use crate::decode::{DecodeError, Format};
use crate::names;
use crate::vulkan::{MAX_FORMATS, MAX_QUEUE_FAMILIES, PhysicalDevice, Vulkan, two_calls};

/// `VK_STD_vulkan_video_codec_h264_decode` 1.0.0, the version of the Vulkan video headers ash's
/// structures follow (`VK_MAKE_VIDEO_STD_VERSION(1, 0, 0)`).
const STD_HEADER_NAME: &str = "VK_STD_vulkan_video_codec_h264_decode";
const STD_HEADER_VERSION: u32 = 1 << 22;

/// The largest granularity or alignment taken from a driver; answers above it are refused
/// rather than trusted to size pictures and buffers.
const MAX_GRANULARITY: u32 = 64;
const MAX_ALIGNMENT: u64 = 1 << 20;

/// The smallest width and height a session is made for. NVIDIA's driver (580) refused pictures
/// of streams with four or more reference frames, with `VK_ERROR_INVALID_VIDEO_STD_PARAMETERS_KHR`
/// at `vkEndCommandBuffer`, in sessions made for pictures 64 rows tall or fewer, and decoded the
/// same streams in a session made for 256x256 (docs/observations/vulkan-h264-decode.md). A
/// session may be made larger than its pictures, so small streams get one this size.
const SMALLEST_SESSION: u32 = 256;

/// What the driver answered for the profile, as Pieria uses it.
#[derive(Debug, Clone, Copy)]
pub(super) struct DecodeCaps {
    /// Whether decoded pictures go straight into their DPB slot's picture
    /// (`DPB_AND_OUTPUT_COINCIDE`), rather than into a picture of their own beside it.
    pub(super) coincide: bool,
    /// Whether DPB pictures can be copied from one slot to another, to fill frames inferred
    /// for gaps in `frame_num`; set by [`candidate`] from the picture formats.
    pub(super) conceal: bool,
    /// The size of the pictures: the coded size rounded up to the access granularity.
    pub(super) extent: [u32; 2],
    /// The largest size the session is made for: the pictures', but at least
    /// [`SMALLEST_SESSION`] each way where the device allows (see there).
    pub(super) session_extent: [u32; 2],
    /// `minBitstreamBufferSizeAlignment`: slices start at offset 0, which meets any offset
    /// alignment.
    pub(super) size_alignment: u64,
    /// What the driver answered, to check each later sequence against as the first was.
    pub(super) answer: Answer,
}

/// A device that decodes the format, and what's needed to open a decoder on it.
pub(super) struct Candidate {
    pub(super) handle: vk::PhysicalDevice,
    pub(super) name: String,
    pub(super) profile: Profile,
    pub(super) caps: DecodeCaps,
    pub(super) std_header: vk::ExtensionProperties,
    /// The decode queue's family, then the family pictures are copied out on.
    pub(super) families: (u32, u32),
    pub(super) memory: vk::PhysicalDeviceMemoryProperties,
}

/// The device numbered `index` as a candidate for `format`, or why it isn't one.
pub(super) fn candidate(
    vulkan: &Vulkan,
    index: usize,
    format: &Format,
) -> Result<Candidate, DecodeError> {
    let refuse = |why: String| DecodeError::Unsupported(why);
    let device = vulkan
        .device(index)
        .ok_or_else(|| refuse("no such device".to_owned()))?;
    if !decodes_h264(vulkan, index) {
        return Err(refuse("the device doesn't offer H.264 decoding".to_owned()));
    }
    if device.properties.api_version < vk::API_VERSION_1_3 || !features(vulkan, device) {
        return Err(refuse(
            "the device lacks Vulkan 1.3, synchronization2 or timeline semaphores".to_owned(),
        ));
    }
    let profile = Profile {
        idc: u32::from(format.profile_idc),
        interlaced: format.interlaced,
    };
    let (mut caps, std_header) = capabilities(vulkan, device, profile, format)?;
    if names::text(&std_header.extension_name) != STD_HEADER_NAME
        || std_header.spec_version < STD_HEADER_VERSION
    {
        return Err(refuse(
            "the driver's H.264 header version isn't one Pieria knows".to_owned(),
        ));
    }
    caps.conceal = check_formats(vulkan, device, profile, caps.coincide)?;
    let families = families(vulkan, device)?.ok_or_else(|| {
        refuse("the device has no queue that decodes H.264 beside one that copies".to_owned())
    })?;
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
        caps,
        std_header: vk::ExtensionProperties {
            spec_version: STD_HEADER_VERSION,
            ..std_header
        },
        families,
        memory,
    })
}

/// Whether the device lists the extensions for H.264 decoding and the loader has the video
/// queries.
pub(super) fn decodes_h264(vulkan: &Vulkan, index: usize) -> bool {
    let listed = |device: &PhysicalDevice| {
        EXTENSIONS
            .iter()
            .all(|name| device.has(&name.to_string_lossy()))
    };
    vulkan.video.is_some() && vulkan.device(index).is_some_and(listed)
}

/// Whether the device offers synchronization2 and timeline semaphores.
fn features(vulkan: &Vulkan, device: &PhysicalDevice) -> bool {
    let mut vulkan_12 = vk::PhysicalDeviceVulkan12Features::default();
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut vulkan_12)
        .push_next(&mut vulkan_13);
    // SAFETY: the device is Vulkan 1.3, so vkGetPhysicalDeviceFeatures2 and the chained
    // VkPhysicalDeviceVulkan12Features and 13Features are valid for it; each has its sType set
    // and lives until the call returns.
    unsafe {
        vulkan
            .instance
            .get_physical_device_features2(device.handle, &mut features)
    };
    vulkan_12.timeline_semaphore == vk::TRUE && vulkan_13.synchronization2 == vk::TRUE
}

/// What the driver answered for a decode profile: `VkVideoCapabilitiesKHR`,
/// `VkVideoDecodeCapabilitiesKHR` and `VkVideoDecodeH264CapabilitiesKHR`, as plain values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Answer {
    pub(super) min_extent: [u32; 2],
    pub(super) max_extent: [u32; 2],
    pub(super) granularity: [u32; 2],
    pub(super) max_dpb_slots: u32,
    pub(super) max_references: u32,
    pub(super) offset_alignment: u64,
    pub(super) size_alignment: u64,
    /// `VkVideoDecodeCapabilityFlagsKHR`.
    pub(super) flags: u32,
    /// `maxLevelIdc`, as `StdVideoH264LevelIdc` numbers levels.
    pub(super) max_level: u32,
}

/// The decoder's capabilities for `profile`, checked against `format`, and its codec header.
fn capabilities(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
    format: &Format,
) -> Result<(DecodeCaps, vk::ExtensionProperties), DecodeError> {
    let Some(video) = &vulkan.video else {
        return Err(DecodeError::Unsupported(
            "the loader lacks the video queries".to_owned(),
        ));
    };
    let mut h264 = vk::VideoDecodeH264CapabilitiesKHR::default();
    let mut decode = vk::VideoDecodeCapabilitiesKHR {
        p_next: ptr::from_mut(&mut h264).cast::<c_void>(),
        ..Default::default()
    };
    let mut caps = vk::VideoCapabilitiesKHR {
        p_next: ptr::from_mut(&mut decode).cast::<c_void>(),
        ..Default::default()
    };
    let get = video.fp().get_physical_device_video_capabilities_khr;
    // SAFETY: the loader has the function (`video` is only there if it has) and the device lists
    // VK_KHR_video_queue, VK_KHR_video_decode_queue and VK_KHR_video_decode_h264, which define
    // every structure here. The profile names one codec operation, one chroma subsampling and
    // one bit depth, and chains the H.264 decode profile; `caps` chains the decode and H.264
    // decode capabilities, as an H.264 decode profile requires
    // (VUID-vkGetPhysicalDeviceVideoCapabilitiesKHR-pVideoProfile-07184 and -07185). All live
    // until the call returns.
    let result = profile.with(|info, _| unsafe { get(device.handle, info, &mut caps) });
    if super::super::video::NOT_SUPPORTED.contains(&result) {
        return Err(DecodeError::Unsupported(format!(
            "the device doesn't decode {}",
            profile.describe()
        )));
    }
    if result != vk::Result::SUCCESS {
        return Err(DecodeError::Vulkan(
            "vkGetPhysicalDeviceVideoCapabilitiesKHR",
            result.as_raw(),
        ));
    }
    let answer = Answer {
        min_extent: [caps.min_coded_extent.width, caps.min_coded_extent.height],
        max_extent: [caps.max_coded_extent.width, caps.max_coded_extent.height],
        granularity: [
            caps.picture_access_granularity.width,
            caps.picture_access_granularity.height,
        ],
        max_dpb_slots: caps.max_dpb_slots,
        max_references: caps.max_active_reference_pictures,
        offset_alignment: caps.min_bitstream_buffer_offset_alignment,
        size_alignment: caps.min_bitstream_buffer_size_alignment,
        flags: decode.flags.as_raw(),
        max_level: h264.max_level_idc,
    };
    Ok((fit(&answer, format)?, caps.std_header_version))
}

/// How a decoder answering `answer` holds pictures of `format`, or why it can't.
pub(super) fn fit(answer: &Answer, format: &Format) -> Result<DecodeCaps, DecodeError> {
    let refuse = |why: String| Err(DecodeError::Unsupported(why));
    if answer
        .granularity
        .iter()
        .any(|&g| g == 0 || g > MAX_GRANULARITY)
        || answer.offset_alignment > MAX_ALIGNMENT
        || answer.size_alignment > MAX_ALIGNMENT
    {
        return refuse("the driver answers an unlikely granularity or alignment".to_owned());
    }
    let [width, height] = [0, 1].map(|axis| {
        let size = format.coded_extent.get(axis).copied().unwrap_or(0);
        size.next_multiple_of(answer.granularity.get(axis).copied().unwrap_or(1))
    });
    let ([min_w, min_h], [max_w, max_h]) = (answer.min_extent, answer.max_extent);
    if !(min_w..=max_w).contains(&width) || !(min_h..=max_h).contains(&height) {
        return refuse(format!(
            "a {width}x{height} picture is outside the device's sizes, {min_w}x{min_h} to {max_w}x{max_h}"
        ));
    }
    if u32::from(format.slots) > answer.max_dpb_slots
        || u32::from(format.references) > answer.max_references
    {
        return refuse(format!(
            "the stream needs {} DPB slots and {} references; the device has {} and {}",
            format.slots, format.references, answer.max_dpb_slots, answer.max_references
        ));
    }
    if std_level(format.level_idc).is_none_or(|level| level > answer.max_level) {
        return refuse(format!(
            "H.264 level_idc {} is above the device's highest",
            format.level_idc
        ));
    }
    let has = |flag: vk::VideoDecodeCapabilityFlagsKHR| answer.flags & flag.as_raw() != 0;
    let coincide = has(vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_COINCIDE);
    if !coincide && !has(vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_DISTINCT) {
        return refuse("the driver offers neither way of holding decoded pictures".to_owned());
    }
    let session_extent =
        [(width, max_w), (height, max_h)].map(|(size, max)| size.max(SMALLEST_SESSION.min(max)));
    Ok(DecodeCaps {
        coincide,
        conceal: false,
        extent: [width, height],
        session_extent,
        size_alignment: answer.size_alignment.max(1),
        answer: *answer,
    })
}

/// Checks the driver offers NV12 pictures with optimal tiling for the decoder, and lets the
/// pictures decoded into be copied from; says whether DPB pictures may also be copied into, to
/// fill frames inferred for gaps.
fn check_formats(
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
    let Some(dpb_usages) = nv12_usages(vulkan, device, profile, references)? else {
        return refuse("the device has no NV12 reference pictures for decoding");
    };
    let Some(output_usages) = nv12_usages(vulkan, device, profile, output)? else {
        return refuse("the device has no NV12 pictures to decode into");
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

/// Whether the driver takes an NV12 image with optimal tiling for `usage` with `profile`, as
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
            format: NV12,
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

/// The image usages the driver allows for NV12 with optimal tiling for `usage` with `profile`,
/// or None where it doesn't offer that format.
fn nv12_usages(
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
            if super::super::video::NOT_SUPPORTED.contains(&result) {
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
        .find(|f| f.format == NV12 && f.image_tiling == vk::ImageTiling::OPTIMAL)
        .map(|f| f.image_usage_flags))
}

/// One queue family as the device describes it: `queueFlags`, the video codec operations it
/// offers, its number of queues, and whether it copies parts of images (its
/// `minImageTransferGranularity` is 1x1x1).
pub(super) type Family = (u32, u32, u32, bool);

/// The family to decode on and the family to copy pictures out on, as [`choose_families`]
/// picks them.
fn families(vulkan: &Vulkan, device: &PhysicalDevice) -> Result<Option<(u32, u32)>, DecodeError> {
    let listed = vulkan
        .queue_families(device)
        .map_err(|e| failure(e, "vkGetPhysicalDeviceQueueFamilyProperties2"))?;
    let get = vulkan
        .instance
        .fp_v1_0()
        .get_physical_device_queue_family_properties;
    let blank = vk::QueueFamilyProperties::default();
    let granularities = two_calls(&vulkan.limits, MAX_QUEUE_FAMILIES, blank, |count, out| {
        // SAFETY: a physical device of this instance; `count` points to a u32 and `out` is null
        // or points to `*count` structures.
        unsafe { get(device.handle, count, out) };
        vk::Result::SUCCESS
    })
    .map_err(|e| failure(e, "vkGetPhysicalDeviceQueueFamilyProperties"))?;
    let whole = vk::Extent3D {
        width: 1,
        height: 1,
        depth: 1,
    };
    let families: Vec<Family> = listed
        .iter()
        .zip(&granularities.items)
        .map(|(&(flags, ops, count), p)| {
            (flags, ops, count, p.min_image_transfer_granularity == whole)
        })
        .collect();
    Ok(choose_families(&families))
}

/// The family to decode on (one with a video decode queue offering H.264 decoding) and the
/// family to copy pictures out on: a transfer-only family that copies parts of images, since
/// copy engines run beside the decoder, else a graphics or compute family (which always copy
/// parts of images), else the decode family itself if it does. `None` where nothing decodes or
/// nothing copies.
pub(super) fn choose_families(families: &[Family]) -> Option<(u32, u32)> {
    let index = |i: usize| u32::try_from(i).ok();
    let graphics_or_compute = vk::QueueFlags::GRAPHICS.as_raw() | vk::QueueFlags::COMPUTE.as_raw();
    let transfer = vk::QueueFlags::TRANSFER.as_raw();
    let decodes = vk::QueueFlags::VIDEO_DECODE_KHR.as_raw();
    let h264 = vk::VideoCodecOperationFlagsKHR::DECODE_H264.as_raw();
    let decode = families
        .iter()
        .position(|&(flags, ops, count, _)| flags & decodes != 0 && ops & h264 != 0 && count > 0)?;
    let dedicated = families.iter().position(|&(flags, _, count, parts)| {
        count > 0 && parts && flags & transfer != 0 && flags & (graphics_or_compute | decodes) == 0
    });
    let general = families
        .iter()
        .position(|&(flags, _, count, _)| count > 0 && flags & graphics_or_compute != 0);
    let own = families
        .get(decode)
        .filter(|&&(flags, _, _, parts)| parts && flags & (transfer | graphics_or_compute) != 0)
        .map(|_| decode);
    let copy = dedicated.or(general).or(own)?;
    Some((index(decode)?, index(copy)?))
}

/// Checks the device has every device-level function the decoder calls: ash puts a stub that
/// panics in place of one a driver lacks.
pub(super) fn device_functions(vulkan: &Vulkan, device: &ash::Device) -> Result<(), DecodeError> {
    const FUNCTIONS: [&std::ffi::CStr; 15] = [
        c"vkCreateVideoSessionKHR",
        c"vkDestroyVideoSessionKHR",
        c"vkGetVideoSessionMemoryRequirementsKHR",
        c"vkBindVideoSessionMemoryKHR",
        c"vkCreateVideoSessionParametersKHR",
        c"vkUpdateVideoSessionParametersKHR",
        c"vkDestroyVideoSessionParametersKHR",
        c"vkCmdBeginVideoCodingKHR",
        c"vkCmdEndVideoCodingKHR",
        c"vkCmdControlVideoCodingKHR",
        c"vkCmdDecodeVideoKHR",
        c"vkQueueSubmit2",
        c"vkCmdPipelineBarrier2",
        c"vkWaitSemaphores",
        c"vkGetSemaphoreCounterValue",
    ];
    for name in FUNCTIONS {
        // SAFETY: a device created from this instance and a NUL-terminated name.
        let found = unsafe {
            (vulkan.instance.fp_v1_0().get_device_proc_addr)(device.handle(), name.as_ptr())
        };
        if found.is_none() {
            return Err(DecodeError::Unsupported(format!(
                "the driver lacks {}",
                name.to_string_lossy()
            )));
        }
    }
    Ok(())
}

pub(super) fn failure(e: crate::Failure, call: &'static str) -> DecodeError {
    match e {
        crate::Failure::Limit(e) => DecodeError::Limit(e),
        crate::Failure::Vulkan(code) => DecodeError::Vulkan(call, code),
    }
}

#[cfg(test)]
mod tests;
