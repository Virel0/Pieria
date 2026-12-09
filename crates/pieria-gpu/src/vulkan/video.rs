//! The video questions: which codec operations a device's queue families offer, and what it can
//! do for each profile.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::codec::{CodecCapabilities, CodecProfile};
use super::{
    Listed, MAX_FORMATS, MAX_QUEUE_FAMILIES, PhysicalDevice, VIDEO_QUEUE, Vulkan, check,
    has_function, two_calls,
};
use crate::driver::{
    BIT_DEPTHS, CHROMA, CapsAnswer, DeviceAnswer, Driver, EncodeAnswer, Failure, Formats,
    ProfileQuery, Usage,
};

/// `VK_KHR_video_queue`'s instance-level functions, where the loader has both.
pub(super) fn functions(
    entry: &ash::Entry,
    instance: &ash::Instance,
) -> Option<ash::khr::video_queue::Instance> {
    // ash puts a stub that panics in place of a function the loader lacks, so check first.
    let both = has_function(entry, instance, c"vkGetPhysicalDeviceVideoCapabilitiesKHR")
        && has_function(
            entry,
            instance,
            c"vkGetPhysicalDeviceVideoFormatPropertiesKHR",
        );
    both.then(|| ash::khr::video_queue::Instance::new(entry, instance))
}

/// The results that mean the device doesn't run a profile, or offers no format for a usage.
pub(super) const NOT_SUPPORTED: [vk::Result; 6] = [
    vk::Result::ERROR_VIDEO_PROFILE_OPERATION_NOT_SUPPORTED_KHR,
    vk::Result::ERROR_VIDEO_PROFILE_FORMAT_NOT_SUPPORTED_KHR,
    vk::Result::ERROR_VIDEO_PROFILE_CODEC_NOT_SUPPORTED_KHR,
    vk::Result::ERROR_VIDEO_PICTURE_LAYOUT_NOT_SUPPORTED_KHR,
    vk::Result::ERROR_FORMAT_NOT_SUPPORTED,
    vk::Result::ERROR_IMAGE_USAGE_NOT_SUPPORTED_KHR,
];

impl Driver for Vulkan {
    fn device_count(&self) -> usize {
        self.devices.len()
    }

    fn extensions(&self, device: usize) -> &[String] {
        self.device(device).map_or(&[], |d| &d.extensions)
    }

    fn problems(&self, device: usize) -> &[String] {
        self.device(device).map_or(&[], |d| &d.problems)
    }

    fn properties(&self, device: usize) -> DeviceAnswer {
        self.device(device)
            .map(|d| d.answer(&self.instance))
            .unwrap_or_default()
    }

    fn video_operations(&self, device: usize) -> Result<u32, Failure> {
        let Some(device) = self
            .device(device)
            .filter(|d| d.is_1_1() && d.has(VIDEO_QUEUE))
        else {
            return Ok(0);
        };
        Ok(self
            .queue_families(device)?
            .iter()
            .fold(0, |all, &(_, operations, _)| all | operations))
    }

    fn video_capabilities(
        &self,
        device: usize,
        query: &ProfileQuery,
    ) -> Result<Option<CapsAnswer>, Failure> {
        let (Some(device), Some(video)) = (self.video_device(device, query), &self.video) else {
            return Ok(None);
        };
        let codec_profile = CodecProfile::new(query);
        let profile = profile_info(query, &codec_profile);
        let mut codec_caps = CodecCapabilities::new(query.operation);
        // One pointer to the codec's structure, for whichever of the two is chained: taking a
        // second would invalidate the first under Rust's aliasing rules.
        let codec_next = codec_caps.as_next();
        let mut decode = vk::VideoDecodeCapabilitiesKHR {
            p_next: codec_next,
            ..Default::default()
        };
        let mut encode = vk::VideoEncodeCapabilitiesKHR {
            p_next: codec_next,
            ..Default::default()
        };
        let mut caps = vk::VideoCapabilitiesKHR {
            p_next: if query.operation.encodes() {
                ptr::from_mut(&mut encode).cast::<c_void>()
            } else {
                ptr::from_mut(&mut decode).cast::<c_void>()
            },
            ..Default::default()
        };
        let get = video.fp().get_physical_device_video_capabilities_khr;
        // SAFETY: the loader has the function and the device lists VK_KHR_video_queue and the
        // codec's extension, so the call and its codec structures are valid for it. The profile
        // has one codec operation, and one chroma subsampling bit and one bit depth bit, as
        // VkVideoProfileInfoKHR requires, and chains its codec's profile structure. `caps` chains
        // the decode or encode capabilities structure and the codec's own, which the query
        // requires for that operation. Every structure has its sType set and lives until the
        // call returns.
        let result = unsafe { get(device.handle, &profile, &mut caps) };
        if NOT_SUPPORTED.contains(&result) {
            return Ok(None);
        }
        check(result)?;
        Ok(Some(CapsAnswer {
            min_extent: [caps.min_coded_extent.width, caps.min_coded_extent.height],
            max_extent: [caps.max_coded_extent.width, caps.max_coded_extent.height],
            max_dpb_slots: caps.max_dpb_slots,
            max_active_references: caps.max_active_reference_pictures,
            decode_flags: decode.flags.as_raw(),
            encode: query.operation.encodes().then_some(EncodeAnswer {
                rate_control_modes: encode.rate_control_modes.as_raw(),
                max_quality_levels: encode.max_quality_levels,
                max_bitrate: encode.max_bitrate,
            }),
        }))
    }

    fn video_formats(
        &self,
        device: usize,
        query: &ProfileQuery,
        usage: Usage,
    ) -> Result<Formats, Failure> {
        let (Some(device), Some(video)) = (self.video_device(device, query), &self.video) else {
            return Ok(Formats::default());
        };
        let codec_profile = CodecProfile::new(query);
        let profile = profile_info(query, &codec_profile);
        let list = vk::VideoProfileListInfoKHR {
            profile_count: 1,
            p_profiles: &profile,
            ..Default::default()
        };
        let image_usage = match (query.operation.encodes(), usage) {
            (false, Usage::Picture) => vk::ImageUsageFlags::VIDEO_DECODE_DST_KHR,
            (false, Usage::Dpb) => vk::ImageUsageFlags::VIDEO_DECODE_DPB_KHR,
            (true, Usage::Picture) => vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR,
            (true, Usage::Dpb) => vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR,
        };
        let info = vk::PhysicalDeviceVideoFormatInfoKHR {
            p_next: ptr::from_ref(&list).cast::<c_void>(),
            image_usage,
            ..Default::default()
        };
        let get = video.fp().get_physical_device_video_format_properties_khr;
        let blank = vk::VideoFormatPropertiesKHR::default();
        let listed = two_calls(&self.limits, MAX_FORMATS, blank, |count, out| {
            // SAFETY: as for the capabilities query, the function, the device and the profile
            // are valid; the profile list holds that one profile and the usage is a video usage
            // of its operation, as the query requires.
            // `out` is null or points to `*count` structures with their sType set.
            let result = unsafe { get(device.handle, &info, count, out) };
            if NOT_SUPPORTED.contains(&result) {
                *count = 0;
                return vk::Result::SUCCESS;
            }
            result
        })?;
        let Listed { items, cut } = listed;
        Ok(Formats {
            formats: items.iter().map(|f| f.format.as_raw()).collect(),
            cut,
        })
    }
}

impl Vulkan {
    /// Each of the device's queue families, at most [`MAX_QUEUE_FAMILIES`] of them: its
    /// `queueFlags`, the video codec operations it offers and its number of queues. The device
    /// must be Vulkan 1.1 or later and list VK_KHR_video_queue.
    pub(super) fn queue_families(
        &self,
        device: &PhysicalDevice,
    ) -> Result<Vec<(u32, u32, u32)>, Failure> {
        let families = self
            .instance
            .fp_v1_1()
            .get_physical_device_queue_family_properties2;
        let handle = device.handle;
        let mut count = 0;
        // SAFETY: the device is Vulkan 1.1 or later; `count` points to a u32, and a null array
        // asks for the count alone.
        unsafe { families(handle, &mut count, ptr::null_mut()) };
        let room = super::bounded::<(
            vk::QueueFamilyProperties2,
            vk::QueueFamilyVideoPropertiesKHR,
        )>(count.min(MAX_QUEUE_FAMILIES), &self.limits)?;
        let mut video = vec![vk::QueueFamilyVideoPropertiesKHR::default(); room];
        let mut properties: Vec<vk::QueueFamilyProperties2> = video
            .iter_mut()
            .map(|v| vk::QueueFamilyProperties2 {
                p_next: ptr::from_mut(v).cast::<c_void>(),
                ..Default::default()
            })
            .collect();
        let mut written = u32::try_from(properties.len()).unwrap_or(0);
        // SAFETY: `properties` holds `written` structures, each with its sType set and chaining
        // its own VkQueueFamilyVideoPropertiesKHR in `video`, which the device's
        // VK_KHR_video_queue makes valid (VUID-VkQueueFamilyProperties2-pNext-pNext). Neither
        // vector moves or is touched until the call returns.
        unsafe { families(handle, &mut written, properties.as_mut_ptr()) };
        let written = usize::try_from(written).unwrap_or(0);
        Ok(properties
            .iter()
            .zip(&video)
            .take(written)
            .map(|(p, v)| {
                let family = p.queue_family_properties;
                (
                    family.queue_flags.as_raw(),
                    v.video_codec_operations.as_raw(),
                    family.queue_count,
                )
            })
            .collect())
    }

    /// The device, if it may be asked about `query`: Vulkan 1.1 or later, with
    /// VK_KHR_video_queue and the codec's extension, and a query of the shape Vulkan requires.
    fn video_device(&self, device: usize, query: &ProfileQuery) -> Option<&PhysicalDevice> {
        let valid = query
            .operation
            .profiles()
            .iter()
            .any(|(p, _)| *p == query.profile)
            && CHROMA.iter().any(|(c, _)| *c == query.chroma)
            && BIT_DEPTHS.iter().any(|(b, _)| *b == query.bit_depth);
        self.device(device).filter(|d| {
            valid && d.is_1_1() && d.has(VIDEO_QUEUE) && d.has(query.operation.extension())
        })
    }
}

/// The `VkVideoProfileInfoKHR` for a query, chaining `codec`, which must outlive its use.
fn profile_info(query: &ProfileQuery, codec: &CodecProfile) -> vk::VideoProfileInfoKHR<'static> {
    vk::VideoProfileInfoKHR {
        p_next: codec.as_next(),
        video_codec_operation: vk::VideoCodecOperationFlagsKHR::from_raw(query.operation.bit()),
        chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::from_raw(query.chroma),
        luma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::from_raw(query.bit_depth),
        chroma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::from_raw(query.bit_depth),
        ..Default::default()
    }
}
