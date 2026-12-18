//! Whether a device offers the features a decoder enables: synchronization2, timeline
//! semaphores, and for VP9 `videoDecodeVP9`.

use std::ptr;

use ash::vk;

use super::super::Profile;
use crate::decode::Codec;
use crate::vulkan::{PhysicalDevice, Vulkan};

/// Whether the device offers synchronization2 and timeline semaphores, and for VP9 the
/// `videoDecodeVP9` feature, which a VP9 decode session needs.
pub(super) fn features(vulkan: &Vulkan, device: &PhysicalDevice, profile: Profile) -> bool {
    let vp9 = profile.codec() == Codec::Vp9;
    let mut vp9_features = super::super::vp9::ffi::Features::default();
    let mut vulkan_12 = vk::PhysicalDeviceVulkan12Features::default();
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default();
    if vp9 {
        vulkan_13.p_next = ptr::from_mut(&mut vp9_features).cast();
    }
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut vulkan_12)
        .push_next(&mut vulkan_13);
    // SAFETY: the device is Vulkan 1.3, so vkGetPhysicalDeviceFeatures2 and the chained
    // VkPhysicalDeviceVulkan12Features and 13Features are valid for it;
    // VkPhysicalDeviceVideoDecodeVP9FeaturesKHR is chained only for VP9, on a device listing
    // VK_KHR_video_decode_vp9, which defines it (`decodes`, checked first). Each has its sType
    // set and lives until the call returns.
    unsafe {
        vulkan
            .instance
            .get_physical_device_features2(device.handle, &mut features)
    };
    vulkan_12.timeline_semaphore == vk::TRUE
        && vulkan_13.synchronization2 == vk::TRUE
        && (!vp9 || vp9_features.video_decode_vp9 == vk::TRUE)
}
