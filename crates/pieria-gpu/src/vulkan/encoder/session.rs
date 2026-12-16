//! The video session: created for the profile and the planned picture size, with two DPB slots
//! and one active reference, and bound to the memory the driver asks for.

use std::ptr;

use ash::vk;

use super::{Encoder, Owned};
use crate::encode::EncodeError;

/// The most memory bindings Pieria reads for a session; drivers ask for a few.
const MAX_BINDINGS: u32 = 64;

impl Encoder<'_> {
    pub(super) fn create_session(
        &mut self,
        std_header: &vk::ExtensionProperties,
    ) -> Result<(), EncodeError> {
        let [width, height] = self.plan.coded_extent;
        let create = self.video.fp().create_video_session_khr;
        let device = self.device.handle();
        let family = self.queues.encode_family;
        let mut session = vk::VideoSessionKHR::null();
        let format = self.profile.format();
        let av1 = super::av1::ffi::SessionCreateInfo::at_most(self.plan.level.std);
        let next = if self.plan.codec.is_av1() {
            ptr::from_ref(&av1).cast()
        } else {
            ptr::null()
        };
        let result = self.profile.with(|profile, _| {
            let info = vk::VideoSessionCreateInfoKHR {
                p_next: next,
                queue_family_index: family,
                p_video_profile: profile,
                picture_format: format,
                max_coded_extent: vk::Extent2D { width, height },
                reference_picture_format: format,
                max_dpb_slots: 2,
                max_active_reference_pictures: 1,
                p_std_header_version: std_header,
                ..Default::default()
            };
            // SAFETY: the family is the encode family the device was created with, which
            // offers the codec's encoding (VUID-vkCreateVideoSessionKHR-pCreateInfo-04876). The
            // profile is one the driver gave capabilities for, and the plan keeps the extent
            // within its smallest and largest, two DPB slots and one reference within its
            // maxima, the format among those it offers for pictures and references, and the
            // header named as it named it, at a version no newer
            // (VUID-VkVideoSessionCreateInfoKHR-pStdHeaderVersion-07191). For AV1 the session
            // is bounded to the planned level, no higher than the driver's maximum, which
            // VkVideoEncodeAV1SessionCreateInfoKHR (chained only then) allows; the device was
            // created with videoEncodeAV1. No allocator.
            unsafe { create(device, &info, ptr::null(), &mut session) }
        });
        check(result, "vkCreateVideoSessionKHR")?;
        self.session = session;
        let at = self.owned.len();
        self.own(Owned::Session(session));
        let bound = self.bind_session_memory();
        // Puts the session after its memory in the list, so it's destroyed first: Vulkan lets
        // memory be freed while bound to an object that isn't used again, but this order needs
        // no such rule. Done on failure too, as the list is what Drop frees.
        if let Some(created) = self.owned.get_mut(at..) {
            created.rotate_left(1);
        }
        bound
    }

    /// Gives the session the memory it asks for, preferring memory on the device.
    fn bind_session_memory(&mut self) -> Result<(), EncodeError> {
        let get = self.video.fp().get_video_session_memory_requirements_khr;
        let (device, session) = (self.device.handle(), self.session);
        let blank = vk::VideoSessionMemoryRequirementsKHR::default();
        let listed = crate::vulkan::two_calls(
            &pieria_core::Limits::default(),
            MAX_BINDINGS,
            blank,
            |count, out| {
                // SAFETY: a session of this device; `count` points to a u32 and `out` is null
                // or points to `*count` structures with their sType set.
                unsafe { get(device, session, count, out) }
            },
        )
        .map_err(|e| failure(e, "vkGetVideoSessionMemoryRequirementsKHR"))?;
        if listed.cut {
            return Err(EncodeError::Unsupported(
                "the session asks for too many memory bindings".to_owned(),
            ));
        }
        let mut binds = Vec::with_capacity(listed.items.len());
        for requirement in &listed.items {
            let memory = self.allocate(
                &requirement.memory_requirements,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )?;
            binds.push(vk::BindVideoSessionMemoryInfoKHR {
                memory_bind_index: requirement.memory_bind_index,
                memory,
                memory_offset: 0,
                memory_size: requirement.memory_requirements.size,
                ..Default::default()
            });
        }
        if binds.is_empty() {
            return Ok(());
        }
        let bind = self.video.fp().bind_video_session_memory_khr;
        let count = u32::try_from(binds.len()).unwrap_or(0);
        // SAFETY: each binding is one the driver listed, once, with memory allocated from a
        // type its requirements allow, of exactly the size it asked for, at offset 0 (a
        // multiple of any alignment); the session's memory isn't bound yet
        // (VUID-vkBindVideoSessionMemoryKHR-videoSession-07195).
        let result = unsafe { bind(device, session, count, binds.as_ptr()) };
        check(result, "vkBindVideoSessionMemoryKHR")
    }
}

pub(super) fn check(result: vk::Result, call: &'static str) -> Result<(), EncodeError> {
    if result == vk::Result::SUCCESS {
        Ok(())
    } else {
        Err(EncodeError::Vulkan(call, result.as_raw()))
    }
}

pub(super) fn failure(e: crate::Failure, call: &'static str) -> EncodeError {
    match e {
        crate::Failure::Limit(e) => EncodeError::Limit(e),
        crate::Failure::Vulkan(code) => EncodeError::Vulkan(call, code),
    }
}
