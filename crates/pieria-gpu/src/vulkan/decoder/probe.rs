//! Whether a device can decode a stream's format: its Vulkan version, extensions and features,
//! its decoder's capabilities for the stream's codec, profile, bit depth and picture layout, its
//! picture formats, and a queue that decodes beside one that copies pictures out.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::Profile;
use crate::decode::{Codec, DecodeError, Format};
use crate::names;
use crate::vulkan::{MAX_QUEUE_FAMILIES, PhysicalDevice, Vulkan, two_calls};

/// `VK_STD_vulkan_video_codec_h264_decode`, `VK_STD_vulkan_video_codec_h265_decode` and
/// `VK_STD_vulkan_video_codec_av1_decode` 1.0.0, the versions of the Vulkan video headers ash's
/// structures follow (`VK_MAKE_VIDEO_STD_VERSION(1, 0, 0)`).
const STD_HEADER_H264: &str = "VK_STD_vulkan_video_codec_h264_decode";
const STD_HEADER_H265: &str = "VK_STD_vulkan_video_codec_h265_decode";
const STD_HEADER_AV1: &str = "VK_STD_vulkan_video_codec_av1_decode";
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
    /// Whether decodes report their status: for AV1, where the decode family answers result
    /// status queries.
    pub(super) status_queries: bool,
    /// Whether pictures go through the picture shader on their way out, so the copy family is
    /// one that computes.
    pub(super) compute: bool,
}

/// The family to copy pictures out on where they go through the picture shader first: the
/// first with a compute queue, if the device runs the shader.
fn compute_family(vulkan: &Vulkan, device: &PhysicalDevice) -> Result<u32, DecodeError> {
    if let Some(why) = crate::vulkan::compute::unsuitable(vulkan, device) {
        return Err(DecodeError::Unsupported(why.to_owned()));
    }
    let listed = vulkan
        .queue_families(device)
        .map_err(|e| failure(e, "vkGetPhysicalDeviceQueueFamilyProperties2"))?;
    (0u32..)
        .zip(&listed)
        .find(|(_, (flags, _, count))| flags & vk::QueueFlags::COMPUTE.as_raw() != 0 && *count > 0)
        .map(|(index, _)| index)
        .ok_or_else(|| DecodeError::Unsupported("the device has no compute queue".to_owned()))
}

/// The device numbered `index` as a candidate for `format`, or why it isn't one.
pub(super) fn candidate(
    vulkan: &Vulkan,
    index: usize,
    format: &Format,
    compute: bool,
) -> Result<Candidate, DecodeError> {
    let refuse = |why: String| DecodeError::Unsupported(why);
    let device = vulkan
        .device(index)
        .ok_or_else(|| refuse("no such device".to_owned()))?;
    if format.codec == Codec::Vc1 {
        return Err(refuse("Vulkan Video doesn't decode VC-1".to_owned()));
    }
    if format.codec == Codec::Vp9 {
        return Err(refuse(
            "Pieria doesn't decode VP9 through Vulkan Video yet".to_owned(),
        ));
    }
    let profile = Profile::of(format);
    if !decodes(vulkan, index, profile) {
        return Err(refuse(format!(
            "the device doesn't offer {} decoding",
            codec_name(format.codec)
        )));
    }
    if device.properties.api_version < vk::API_VERSION_1_3 || !features(vulkan, device) {
        return Err(refuse(
            "the device lacks Vulkan 1.3, synchronization2 or timeline semaphores".to_owned(),
        ));
    }
    let (mut caps, std_header) = capabilities(vulkan, device, profile, format)?;
    let header = match format.codec {
        Codec::H264 => STD_HEADER_H264,
        Codec::H265 => STD_HEADER_H265,
        Codec::Av1 => STD_HEADER_AV1,
        // Refused before, in `candidate`: no header matches.
        Codec::Vc1 | Codec::Vp9 => "",
    };
    if names::text(&std_header.extension_name) != header
        || std_header.spec_version < STD_HEADER_VERSION
    {
        return Err(refuse(format!(
            "the driver's {} header version isn't one Pieria knows",
            codec_name(format.codec)
        )));
    }
    caps.conceal = formats::check_formats(vulkan, device, profile, caps.coincide)?;
    let families = families(vulkan, device, profile)?.ok_or_else(|| {
        refuse(format!(
            "the device has no queue that decodes {} beside one that copies",
            codec_name(format.codec)
        ))
    })?;
    let families = if compute {
        (families.0, compute_family(vulkan, device)?)
    } else {
        families
    };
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
        status_queries: format.codec == Codec::Av1
            && super::status::supported(vulkan, device, families.0),
        compute,
    })
}

/// The codec's name, for a refusal.
fn codec_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "H.264",
        Codec::H265 => "H.265",
        Codec::Av1 => "AV1",
        Codec::Vc1 => "VC-1",
        Codec::Vp9 => "VP9",
    }
}

/// Whether the device lists the extensions for decoding the profile's codec and the loader has
/// the video queries.
pub(super) fn decodes(vulkan: &Vulkan, index: usize, profile: Profile) -> bool {
    let listed = |device: &PhysicalDevice| {
        profile
            .extensions()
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
/// `VkVideoDecodeCapabilitiesKHR` and the codec's (`VkVideoDecodeH264CapabilitiesKHR` or
/// `VkVideoDecodeH265CapabilitiesKHR`), as plain values.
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
    /// `maxLevelIdc`, as `StdVideoH264LevelIdc` or `StdVideoH265LevelIdc` numbers levels.
    pub(super) max_level: u32,
    /// The most bytes one picture may take before an AV1 session is sized for its first frame
    /// rather than its sequence's largest: `Limits::max_allocation`.
    pub(super) max_picture_bytes: u64,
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
    let mut h265 = vk::VideoDecodeH265CapabilitiesKHR::default();
    let mut av1 = vk::VideoDecodeAV1CapabilitiesKHR::default();
    let codec: *mut c_void = match profile.codec() {
        Codec::H264 => ptr::from_mut(&mut h264).cast(),
        Codec::H265 => ptr::from_mut(&mut h265).cast(),
        Codec::Av1 => ptr::from_mut(&mut av1).cast(),
        Codec::Vc1 | Codec::Vp9 => ptr::null_mut(),
    };
    let mut decode = vk::VideoDecodeCapabilitiesKHR {
        p_next: codec,
        ..Default::default()
    };
    let mut caps = vk::VideoCapabilitiesKHR {
        p_next: ptr::from_mut(&mut decode).cast::<c_void>(),
        ..Default::default()
    };
    let get = video.fp().get_physical_device_video_capabilities_khr;
    // SAFETY: the loader has the function (`video` is only there if it has) and the device lists
    // VK_KHR_video_queue, VK_KHR_video_decode_queue and the codec's decode extension, which
    // define every structure here. The profile names one codec operation, one chroma
    // subsampling and one bit depth, and chains the codec's decode profile; `caps` chains the
    // decode capabilities and the codec's, as a decode profile of the codec requires
    // (VUID-vkGetPhysicalDeviceVideoCapabilitiesKHR-pVideoProfile-07184 to -07187). All live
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
        max_level: match profile.codec() {
            Codec::H264 => h264.max_level_idc,
            Codec::H265 => h265.max_level_idc,
            Codec::Av1 => av1.max_level,
            Codec::Vc1 | Codec::Vp9 => 0,
        },
        max_picture_bytes: vulkan.limits.max_allocation,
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
    // Pictures of 4:2:0 formats are an even number of samples across and down.
    let rounded = |size: [u32; 2]| {
        [0, 1].map(|axis| {
            let s = size.get(axis).copied().unwrap_or(0);
            s.next_multiple_of(answer.granularity.get(axis).copied().unwrap_or(1))
                .next_multiple_of(2)
        })
    };
    let ([min_w, min_h], [max_w, max_h]) = (answer.min_extent, answer.max_extent);
    let [mut width, mut height] = rounded(format.coded_extent);
    // An AV1 sequence's largest frame is a bound its frames needn't reach (one encoder gives
    // 16384x8704 for 1080p frames): past the device's largest, or past `max_picture_bytes` a
    // picture, the pictures are made the size of the first frame, and a later frame larger
    // than that is refused. A few bytes of stream can't make every buffer that large.
    let bytes =
        |[w, h]: [u32; 2]| u64::from(w) * u64::from(h) * 3 / 2 * Profile::of(format).sample_bytes();
    if format.codec == Codec::Av1
        && (width > max_w || height > max_h || bytes([width, height]) > answer.max_picture_bytes)
    {
        let [_, _, w, h] = format.crop;
        [width, height] = rounded([w, h]);
    }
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
    let level = match format.codec {
        Codec::H264 => super::parameter_sets::std_level(format.level_idc),
        Codec::H265 => super::h265::std_level(format.level_idc),
        Codec::Av1 => super::av1::std_level(format.level_idc),
        Codec::Vc1 | Codec::Vp9 => None,
    };
    if level.is_none_or(|level| level > answer.max_level) {
        return refuse(format!(
            "{} level_idc {} is above the device's highest",
            codec_name(format.codec),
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

/// One queue family as the device describes it: `queueFlags`, the video codec operations it
/// offers, its number of queues, and whether it copies parts of images (its
/// `minImageTransferGranularity` is 1x1x1).
pub(super) type Family = (u32, u32, u32, bool);

/// The family to decode on and the family to copy pictures out on, as [`choose_families`]
/// picks them.
fn families(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
    profile: Profile,
) -> Result<Option<(u32, u32)>, DecodeError> {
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
    Ok(choose_families(&families, profile.operation()))
}

/// The family to decode on (one with a video decode queue offering `operation`) and the
/// family to copy pictures out on: a transfer-only family that copies parts of images, since
/// copy engines run beside the decoder, else a graphics or compute family (which always copy
/// parts of images), else the decode family itself if it does. `None` where nothing decodes or
/// nothing copies.
pub(super) fn choose_families(
    families: &[Family],
    operation: vk::VideoCodecOperationFlagsKHR,
) -> Option<(u32, u32)> {
    let index = |i: usize| u32::try_from(i).ok();
    let graphics_or_compute = vk::QueueFlags::GRAPHICS.as_raw() | vk::QueueFlags::COMPUTE.as_raw();
    let transfer = vk::QueueFlags::TRANSFER.as_raw();
    let decodes = vk::QueueFlags::VIDEO_DECODE_KHR.as_raw();
    let operation = operation.as_raw();
    let decode = families.iter().position(|&(flags, ops, count, _)| {
        flags & decodes != 0 && ops & operation != 0 && count > 0
    })?;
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

mod formats;

#[cfg(test)]
mod tests;
