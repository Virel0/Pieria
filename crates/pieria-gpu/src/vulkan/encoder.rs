//! Encoding H.264, H.265 and AV1 through Vulkan Video: choosing a device whose encoder takes the
//! settings,
//! creating a logical device with a video encode queue and a transfer queue, and everything an
//! encoder owns, freed when it's dropped whatever stopped it.

mod av1;
mod frames;
mod h265;
pub(super) mod memory;
mod params;
mod probe;
mod session;

use std::marker::PhantomData;

use ash::vk;

use self::frames::Slot;
use self::probe::Candidate;
use super::Vulkan;
use crate::encode::{Codec, EncodeError, ParameterSets, Plan, Settings};

/// The profile Pieria encodes: H.264 High, H.265 Main or Main 10, or AV1 Main at 8 or 10 bits,
/// 4:2:0, with a tuning mode; the same chain of structures is given to every call that names
/// the profile, as Vulkan requires.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Profile {
    codec: Codec,
    tuning: vk::VideoEncodeTuningModeKHR,
}

impl Profile {
    /// Calls `f` with the profile and a list holding it, valid during the call.
    fn with<R>(
        self,
        f: impl FnOnce(&vk::VideoProfileInfoKHR<'_>, &vk::VideoProfileListInfoKHR<'_>) -> R,
    ) -> R {
        let high_quality = self.tuning == vk::VideoEncodeTuningModeKHR::HIGH_QUALITY;
        let usage = vk::VideoEncodeUsageInfoKHR::default()
            .video_usage_hints(if high_quality {
                vk::VideoEncodeUsageFlagsKHR::TRANSCODING
            } else {
                vk::VideoEncodeUsageFlagsKHR::DEFAULT
            })
            .tuning_mode(self.tuning);
        let h264 = vk::VideoEncodeH264ProfileInfoKHR {
            p_next: std::ptr::from_ref(&usage).cast(),
            std_profile_idc: vk::native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH,
            ..Default::default()
        };
        let h265 = vk::VideoEncodeH265ProfileInfoKHR {
            p_next: std::ptr::from_ref(&usage).cast(),
            std_profile_idc: if self.codec.ten_bit() {
                vk::native::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN_10
            } else {
                vk::native::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN
            },
            ..Default::default()
        };
        let av1 = av1::ffi::ProfileInfo::main(std::ptr::from_ref(&usage).cast());
        let depth = if self.codec.ten_bit() {
            vk::VideoComponentBitDepthFlagsKHR::TYPE_10
        } else {
            vk::VideoComponentBitDepthFlagsKHR::TYPE_8
        };
        let info = vk::VideoProfileInfoKHR {
            p_next: if self.codec.is_hevc() {
                std::ptr::from_ref(&h265).cast()
            } else if self.codec.is_av1() {
                std::ptr::from_ref(&av1).cast()
            } else {
                std::ptr::from_ref(&h264).cast()
            },
            video_codec_operation: self.operation(),
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::TYPE_420,
            luma_bit_depth: depth,
            chroma_bit_depth: depth,
            ..Default::default()
        };
        let list = vk::VideoProfileListInfoKHR::default().profiles(std::slice::from_ref(&info));
        f(&info, &list)
    }

    /// The codec's encode operation.
    fn operation(self) -> vk::VideoCodecOperationFlagsKHR {
        if self.codec.is_hevc() {
            vk::VideoCodecOperationFlagsKHR::ENCODE_H265
        } else if self.codec.is_av1() {
            vk::VideoCodecOperationFlagsKHR::from_raw(av1::ffi::OPERATION)
        } else {
            vk::VideoCodecOperationFlagsKHR::ENCODE_H264
        }
    }

    /// The format pictures are uploaded and references kept in: NV12's layout, or P010's for
    /// 10-bit.
    fn format(self) -> vk::Format {
        if self.codec.ten_bit() { P010 } else { NV12 }
    }

    /// The device extensions an encoder of this codec needs.
    fn extensions(self) -> [&'static std::ffi::CStr; 3] {
        [
            c"VK_KHR_video_queue",
            c"VK_KHR_video_encode_queue",
            if self.codec.is_hevc() {
                c"VK_KHR_video_encode_h265"
            } else if self.codec.is_av1() {
                av1::ffi::EXTENSION
            } else {
                c"VK_KHR_video_encode_h264"
            },
        ]
    }

    /// The tuning mode's name in the summary.
    pub(crate) fn tuning(self) -> &'static str {
        if self.tuning == vk::VideoEncodeTuningModeKHR::HIGH_QUALITY {
            "high-quality"
        } else {
            "default"
        }
    }
}

/// The picture format Pieria uploads and keeps references in: NV12's layout, a luma plane and
/// an interleaved chroma plane at half size.
const NV12: vk::Format = vk::Format::G8_B8R8_2PLANE_420_UNORM;
/// The same at 10 bits, each sample in the top bits of 16: P010's layout.
const P010: vk::Format = vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16;

/// Something the encoder created, destroyed when it's dropped.
#[derive(Clone, Copy)]
enum Owned {
    Memory(vk::DeviceMemory),
    Buffer(vk::Buffer),
    Image(vk::Image),
    View(vk::ImageView),
    Session(vk::VideoSessionKHR),
    Parameters(vk::VideoSessionParametersKHR),
    QueryPool(vk::QueryPool),
    CommandPool(vk::CommandPool),
    Semaphore(vk::Semaphore),
    Fence(vk::Fence),
}

/// The queues an encoder uses: one that encodes and one that copies pictures in (the same
/// queue where the device has no other).
#[derive(Clone, Copy)]
struct Queues {
    encode_family: u32,
    encode: vk::Queue,
    transfer_family: u32,
    transfer: vk::Queue,
}

/// An H.264, H.265 or AV1 encoder on one device, with its own logical device, video session
/// and parameters.
pub(crate) struct Encoder<'v> {
    device: ash::Device,
    video: ash::khr::video_queue::Device,
    encode: ash::khr::video_encode_queue::Device,
    /// What was created, in order; destroyed in reverse.
    owned: Vec<Owned>,
    queues: Queues,
    memory: vk::PhysicalDeviceMemoryProperties,
    profile: Profile,
    plan: Plan,
    name: String,
    session: vk::VideoSessionKHR,
    parameters: vk::VideoSessionParametersKHR,
    /// H.264's parameter sets, read.
    parameter_sets: Option<ParameterSets>,
    /// The parameter sets every segment starts with, as Annex B; for AV1, the sequence header
    /// OBU.
    header: Vec<u8>,
    overridden: bool,
    dpb: vk::Image,
    dpb_views: [vk::ImageView; 2],
    slots: Vec<Slot>,
    query_pool: vk::QueryPool,
    /// Whether rate control and the quality level were set, by the first picture.
    started: bool,
    /// Whether the DPB image's pictures were put in the DPB layout, by the first picture.
    dpb_ready: bool,
    /// Whether an encode failed part way, leaving the queues in a state not worth recovering.
    broken: bool,
    segments: u64,
    gop_remaining: bool,
    _instance: PhantomData<&'v Vulkan>,
}

/// Opens an encoder for `settings` in `codec` on `device`, or on the first device that takes
/// them.
pub(crate) fn open<'v>(
    vulkan: &'v Vulkan,
    codec: Codec,
    device: Option<usize>,
    settings: &Settings,
) -> Result<Encoder<'v>, EncodeError> {
    if codec == Codec::Hevc10 {
        // The one driver tried read P010 source pictures as 8-bit samples, though it took the
        // format and wrote a valid Main 10 stream (docs/observations/vulkan-h265-encode.md).
        return Err(EncodeError::Unsupported(
            "Pieria doesn't encode H.265 Main 10 through Vulkan Video yet: use NVENC or VA-API"
                .to_owned(),
        ));
    }
    let mut why = EncodeError::Unsupported("Vulkan lists no device".to_owned());
    let devices: Vec<usize> = match device {
        Some(index) if index < vulkan.devices.len() => vec![index],
        Some(_) => {
            return Err(EncodeError::Unsupported(
                "there's no device of that number".to_owned(),
            ));
        }
        None => (0..vulkan.devices.len()).collect(),
    };
    // The reason given is the first from a device that encodes the codec at all, as it says
    // what to change; failing that, the last device's.
    let mut specific = false;
    for index in devices {
        match probe::candidate(vulkan, index, codec, settings) {
            Ok(candidate) => return Encoder::new(vulkan, candidate),
            Err(e @ EncodeError::Unsupported(_)) if !specific => {
                specific = probe::encodes(vulkan, index, codec);
                why = e;
            }
            Err(EncodeError::Unsupported(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Err(why)
}

impl<'v> Encoder<'v> {
    fn new(vulkan: &'v Vulkan, candidate: Candidate) -> Result<Self, EncodeError> {
        let (device, queues) = create_device(vulkan, &candidate)?;
        let video = ash::khr::video_queue::Device::new(&vulkan.instance, &device);
        let encode = ash::khr::video_encode_queue::Device::new(&vulkan.instance, &device);
        // From here the device is owned by `encoder`, whose Drop frees it on any return.
        let mut encoder = Encoder {
            device,
            video,
            encode,
            owned: Vec::new(),
            queues,
            memory: candidate.memory,
            profile: candidate.profile,
            plan: candidate.plan,
            name: candidate.name,
            session: vk::VideoSessionKHR::null(),
            parameters: vk::VideoSessionParametersKHR::null(),
            parameter_sets: None,
            header: Vec::new(),
            overridden: false,
            dpb: vk::Image::null(),
            dpb_views: [vk::ImageView::null(); 2],
            slots: Vec::new(),
            query_pool: vk::QueryPool::null(),
            started: false,
            dpb_ready: false,
            broken: false,
            segments: 0,
            gop_remaining: candidate.gop_remaining,
            _instance: PhantomData,
        };
        encoder.create_session(&candidate.std_header)?;
        encoder.create_parameters()?;
        encoder.create_frames()?;
        Ok(encoder)
    }

    /// The device's name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The plan the encoder carries out.
    pub(crate) fn plan(&self) -> &Plan {
        &self.plan
    }

    /// The profile, for its tuning mode.
    pub(crate) fn profile(&self) -> Profile {
        self.profile
    }

    /// The parameter sets every segment starts with, as Annex B.
    pub(crate) fn header(&self) -> &[u8] {
        &self.header
    }

    /// The parameter sets the driver wrote, and whether it changed any field Pieria set.
    pub(crate) fn parameter_sets(&self) -> (Option<&ParameterSets>, bool) {
        (self.parameter_sets.as_ref(), self.overridden)
    }

    fn own(&mut self, owned: Owned) {
        self.owned.push(owned);
    }
}

impl Drop for Encoder<'_> {
    fn drop(&mut self) {
        let d = &self.device;
        // Unbounded, as destroying anything below needs the device idle and Vulkan has no wait
        // for idle with a time limit. Leaving the objects instead would not help: the instance
        // is destroyed after the encoder, and must outlive every device made from it. A GPU
        // that never finishes holds this until the driver reports the device lost.
        // SAFETY: waiting for the device to go idle has no valid-usage rule beyond a valid
        // device, and makes every submission finish, so nothing destroyed below is in use
        // (VUID-vkDestroyBuffer-buffer-00922 and the like). A failure (a lost device) leaves
        // nothing running either.
        let _ = unsafe { d.device_wait_idle() };
        for owned in self.owned.iter().rev() {
            // SAFETY: each handle was created from this device, is destroyed once, after
            // everything created from it (views before images, parameters before sessions,
            // sessions before their memory, as the list is reversed), and with no allocator, as
            // it was created. Memory may be freed while bound to an image or buffer that isn't
            // used again.
            unsafe {
                match *owned {
                    Owned::Memory(h) => d.free_memory(h, None),
                    Owned::Buffer(h) => d.destroy_buffer(h, None),
                    Owned::Image(h) => d.destroy_image(h, None),
                    Owned::View(h) => d.destroy_image_view(h, None),
                    Owned::Session(h) => {
                        (self.video.fp().destroy_video_session_khr)(d.handle(), h, std::ptr::null())
                    }
                    Owned::Parameters(h) => (self.video.fp().destroy_video_session_parameters_khr)(
                        d.handle(),
                        h,
                        std::ptr::null(),
                    ),
                    Owned::QueryPool(h) => d.destroy_query_pool(h, None),
                    Owned::CommandPool(h) => d.destroy_command_pool(h, None),
                    Owned::Semaphore(h) => d.destroy_semaphore(h, None),
                    Owned::Fence(h) => d.destroy_fence(h, None),
                }
            }
        }
        // SAFETY: every object created from the device was destroyed above
        // (VUID-vkDestroyDevice-device-05137), and its queues are idle.
        unsafe { d.destroy_device(None) };
    }
}

/// Creates the logical device: one encode queue and one transfer queue, the video extensions,
/// and synchronization2 (core in Vulkan 1.3, which the candidate's device is).
fn create_device(
    vulkan: &Vulkan,
    candidate: &Candidate,
) -> Result<(ash::Device, Queues), EncodeError> {
    let (encode_family, transfer_family) = candidate.families;
    let priority = [1.0f32];
    let mut queue_infos = vec![
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(encode_family)
            .queue_priorities(&priority),
    ];
    if transfer_family != encode_family {
        queue_infos.push(
            vk::DeviceQueueCreateInfo::default()
                .queue_family_index(transfer_family)
                .queue_priorities(&priority),
        );
    }
    let extensions = candidate.profile.extensions().map(std::ffi::CStr::as_ptr);
    let mut av1 = av1::ffi::Features {
        video_encode_av1: vk::TRUE,
        ..Default::default()
    };
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    if candidate.profile.codec.is_av1() {
        vulkan_13.p_next = std::ptr::from_mut(&mut av1).cast();
    }
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_infos)
        .enabled_extension_names(&extensions)
        .push_next(&mut vulkan_13);
    // SAFETY: the physical device belongs to this instance and is Vulkan 1.3, so
    // VkPhysicalDeviceVulkan13Features may be chained, and it reported synchronization2 (the
    // one feature enabled there). For AV1, VkPhysicalDeviceVideoEncodeAV1FeaturesKHR follows it,
    // which VK_KHR_video_encode_av1 (enabled) defines, and the device reported videoEncodeAV1,
    // as an AV1 encode session needs (VUID-VkVideoSessionCreateInfoKHR-pVideoProfile-10269).
    // Each queue family index is one it listed with at least one queue, each named once with
    // one queue (VUID-VkDeviceCreateInfo-queueFamilyIndex-02802). Every extension is one it
    // lists, and VK_KHR_video_encode_queue's and the codec extension's dependencies
    // (video_queue, synchronization2) are enabled.
    let device = unsafe {
        vulkan
            .instance
            .create_device(candidate.handle, &info, None)
            .map_err(|e| EncodeError::Vulkan("vkCreateDevice", e.as_raw()))?
    };
    if let Err(e) = probe::device_functions(vulkan, &device) {
        // SAFETY: nothing was created from the device yet.
        unsafe { device.destroy_device(None) };
        return Err(e);
    }
    // SAFETY: each family was created with one queue, so queue 0 of it exists
    // (VUID-vkGetDeviceQueue-queueIndex-00385).
    let (encode, transfer) = unsafe {
        (
            device.get_device_queue(encode_family, 0),
            device.get_device_queue(transfer_family, 0),
        )
    };
    Ok((
        device,
        Queues {
            encode_family,
            encode,
            transfer_family,
            transfer,
        },
    ))
}

#[cfg(test)]
mod tests;
