//! Opening a decoder's session: the first device that decodes the stream's format (and runs
//! the picture shader, where pictures go through it), its logical device and queues.

use ash::vk;

use super::probe::{self, Candidate};
use super::profile::Profile;
use super::{Queues, Session};
use crate::decode::{Codec, DecodeError, Format};
use crate::picture::Process;
use crate::vulkan::Vulkan;

/// Opens a session for `format` on the device numbered `device`, or on the first that decodes
/// it.
#[cfg(test)]
pub(super) fn open(
    vulkan: &Vulkan,
    device: Option<usize>,
    format: &Format,
) -> Result<Session, DecodeError> {
    open_for(vulkan, device, format, None)
}

/// Opens a session as [`open`] does, whose pictures go through the picture shader as `process`
/// says, if it says anything.
pub(super) fn open_for(
    vulkan: &Vulkan,
    device: Option<usize>,
    format: &Format,
    process: Option<Process>,
) -> Result<Session, DecodeError> {
    let count = vulkan.devices.len();
    let devices: Vec<usize> = match device {
        Some(index) if index < count => vec![index],
        Some(_) => {
            return Err(DecodeError::Unsupported(
                "there's no device of that number".to_owned(),
            ));
        }
        None => (0..count).collect(),
    };
    // The reason given is the first from a device that decodes the codec at all, as it says
    // what stands in the way; failing that, the last device's.
    let mut why = DecodeError::Unsupported("Vulkan lists no device".to_owned());
    let mut specific = false;
    for index in devices {
        match probe::candidate(vulkan, index, format, process.is_some()) {
            Ok(candidate) => return Session::new(vulkan, candidate, *format, process),
            Err(e @ DecodeError::Unsupported(_)) if !specific => {
                specific = probe::decodes(vulkan, index, Profile::of(format));
                why = e;
            }
            Err(DecodeError::Unsupported(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Err(why)
}

/// Creates the logical device: one decode queue and one copy queue, the video extensions,
/// synchronization2 and timeline semaphores (core in Vulkan 1.3 and 1.2, which the candidate's
/// device is).
pub(super) fn create_device(
    vulkan: &Vulkan,
    candidate: &Candidate,
) -> Result<(ash::Device, Queues), DecodeError> {
    let (decode_family, copy_family) = candidate.families;
    let priority = [1.0f32];
    let mut queue_infos = vec![
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(decode_family)
            .queue_priorities(&priority),
    ];
    if copy_family != decode_family {
        queue_infos.push(
            vk::DeviceQueueCreateInfo::default()
                .queue_family_index(copy_family)
                .queue_priorities(&priority),
        );
    }
    let extensions = candidate.profile.extensions().map(std::ffi::CStr::as_ptr);
    let mut vulkan_12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let mut vp9 = super::vp9::ffi::Features {
        video_decode_vp9: vk::TRUE,
        ..Default::default()
    };
    if candidate.profile.codec() == Codec::Vp9 {
        vulkan_13.p_next = std::ptr::from_mut(&mut vp9).cast();
    }
    let features = vk::PhysicalDeviceFeatures::default()
        .shader_storage_image_extended_formats(candidate.compute);
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_infos)
        .enabled_extension_names(&extensions)
        .enabled_features(&features)
        .push_next(&mut vulkan_12)
        .push_next(&mut vulkan_13);
    // SAFETY: the physical device belongs to this instance and is Vulkan 1.3, so
    // VkPhysicalDeviceVulkan12Features and 13Features may be chained, and it reported both
    // features enabled (timelineSemaphore, synchronization2), and, where pictures go through the
    // picture shader, shaderStorageImageExtendedFormats (`compute::unsuitable` checked it). For
    // VP9, VkPhysicalDeviceVideoDecodeVP9FeaturesKHR follows 13Features, which
    // VK_KHR_video_decode_vp9 (enabled) defines, and the device reported videoDecodeVP9, as a
    // VP9 decode session needs (`probe::features`). Each
    // queue family index is one it listed with at least one queue, each named once with one
    // queue (VUID-VkDeviceCreateInfo-queueFamilyIndex-02802). Every extension is one it lists, and
    // VK_KHR_video_decode_queue's and the codec's decode extension's dependencies
    // (video_queue, synchronization2) are enabled.
    let device = unsafe {
        vulkan
            .instance
            .create_device(candidate.handle, &info, None)
            .map_err(|e| DecodeError::Vulkan("vkCreateDevice", e.as_raw()))?
    };
    if let Err(e) = probe::device_functions(vulkan, &device) {
        // SAFETY: nothing was created from the device yet.
        unsafe { device.destroy_device(None) };
        return Err(e);
    }
    // SAFETY: each family was created with one queue, so queue 0 of it exists
    // (VUID-vkGetDeviceQueue-queueIndex-00385).
    let (decode, copy) = unsafe {
        (
            device.get_device_queue(decode_family, 0),
            device.get_device_queue(copy_family, 0),
        )
    };
    Ok((
        device,
        Queues {
            decode_family,
            decode,
            copy_family,
            copy,
        },
    ))
}
