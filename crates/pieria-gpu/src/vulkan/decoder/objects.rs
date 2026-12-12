//! The objects a decoder creates: device memory, buffers, images and views, each allocation's
//! size bounded before it's made, and each object recorded so the session's Drop frees it.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::Session;
use crate::decode::DecodeError;
use crate::vulkan::encoder::memory::memory_type;

/// The largest allocation a driver may ask for, for one object or binding; a request for more
/// is refused rather than trusted.
const MAX_DEVICE_ALLOCATION: u64 = 2 << 30;

/// Something the decoder created, destroyed when it's dropped.
#[derive(Clone, Copy)]
pub(super) enum Owned {
    Memory(vk::DeviceMemory),
    Buffer(vk::Buffer),
    Image(vk::Image),
    View(vk::ImageView),
    Session(vk::VideoSessionKHR),
    CommandPool(vk::CommandPool),
    Semaphore(vk::Semaphore),
    QueryPool(vk::QueryPool),
}

impl Owned {
    /// Destroys the object.
    ///
    /// # Safety
    ///
    /// It was created from `device` with no allocator, isn't in use, and nothing created from
    /// it is left; it isn't used again.
    pub(super) unsafe fn destroy(
        self,
        device: &ash::Device,
        video: &ash::khr::video_queue::DeviceFn,
    ) {
        let d = device.handle();
        // SAFETY: as the caller promises.
        unsafe {
            match self {
                Self::Memory(h) => device.free_memory(h, None),
                Self::Buffer(h) => device.destroy_buffer(h, None),
                Self::Image(h) => device.destroy_image(h, None),
                Self::View(h) => device.destroy_image_view(h, None),
                Self::Session(h) => (video.destroy_video_session_khr)(d, h, ptr::null()),
                Self::CommandPool(h) => device.destroy_command_pool(h, None),
                Self::Semaphore(h) => device.destroy_semaphore(h, None),
                Self::QueryPool(h) => device.destroy_query_pool(h, None),
            }
        }
    }
}

/// A host-visible buffer, mapped for as long as it lives.
#[derive(Clone, Copy)]
pub(super) struct Mapped {
    pub(super) buffer: vk::Buffer,
    pub(super) pointer: *mut u8,
    pub(super) size: u64,
}

/// What a buffer is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BufferUse {
    /// Slices the decoder reads: a video buffer naming the profile.
    Bitstream,
    /// Pictures copied out, read back on the host: cached memory where there is some.
    Readback,
}

impl Session {
    pub(super) fn own(&mut self, owned: Owned) {
        self.owned.push(owned);
    }

    /// Allocates memory for `requirements` from a type with `required` flags, preferring
    /// `preferred` ones.
    pub(super) fn allocate(
        &mut self,
        requirements: &vk::MemoryRequirements,
        required: vk::MemoryPropertyFlags,
        preferred: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory, DecodeError> {
        let memory = self.allocate_unowned(requirements, required, preferred)?;
        self.own(Owned::Memory(memory));
        Ok(memory)
    }

    /// As [`Session::allocate`], leaving the memory for the caller to free.
    fn allocate_unowned(
        &self,
        requirements: &vk::MemoryRequirements,
        required: vk::MemoryPropertyFlags,
        preferred: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory, DecodeError> {
        if requirements.size == 0 || requirements.size > MAX_DEVICE_ALLOCATION {
            return Err(DecodeError::Unsupported(format!(
                "the driver asks for {} bytes for one object",
                requirements.size
            )));
        }
        let count = usize::try_from(self.memory.memory_type_count).unwrap_or(0);
        let types = self.memory.memory_types.get(..count).unwrap_or(&[]);
        let index = memory_type(types, requirements.memory_type_bits, required, preferred)
            .ok_or_else(|| {
                DecodeError::Unsupported("no memory type suits the decoder's data".to_owned())
            })?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        // SAFETY: the size isn't zero and the type is one the device lists and the object's
        // requirements allow (VUID-vkAllocateMemory-pAllocateInfo-01714). No allocator.
        unsafe { self.device.allocate_memory(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateMemory", e.as_raw()))
    }

    /// A buffer of `size` bytes in host-visible, coherent memory mapped for its life, and its
    /// memory. Not recorded in [`Session::owned`]: the caller destroys both, or records them.
    pub(super) fn mapped_buffer(
        &self,
        size: u64,
        purpose: BufferUse,
    ) -> Result<(Mapped, vk::DeviceMemory), DecodeError> {
        let (usage, preferred) = match purpose {
            BufferUse::Bitstream => (
                vk::BufferUsageFlags::VIDEO_DECODE_SRC_KHR,
                vk::MemoryPropertyFlags::empty(),
            ),
            BufferUse::Readback => (
                vk::BufferUsageFlags::TRANSFER_DST,
                vk::MemoryPropertyFlags::HOST_CACHED,
            ),
        };
        let device = &self.device;
        let buffer = self.profile.with(|_, list| {
            let info = vk::BufferCreateInfo {
                p_next: if purpose == BufferUse::Bitstream {
                    ptr::from_ref(list).cast::<c_void>()
                } else {
                    ptr::null()
                },
                size,
                usage,
                sharing_mode: vk::SharingMode::EXCLUSIVE,
                ..Default::default()
            };
            // SAFETY: the size isn't zero; a video decode buffer chains the profile list with
            // the decoder's one profile (VUID-VkBufferCreateInfo-usage-04813), which lives until
            // the call returns. No allocator.
            unsafe { device.create_buffer(&info, None) }
        });
        let buffer = buffer.map_err(|e| DecodeError::Vulkan("vkCreateBuffer", e.as_raw()))?;
        let bound = self.bind_mapped(buffer, size, preferred);
        if bound.is_err() {
            // SAFETY: the buffer was just created from this device and isn't in use.
            unsafe { self.device.destroy_buffer(buffer, None) };
        }
        let (pointer, memory) = bound?;
        Ok((
            Mapped {
                buffer,
                pointer,
                size,
            },
            memory,
        ))
    }

    /// Gives `buffer` host-visible coherent memory, mapped whole.
    fn bind_mapped(
        &self,
        buffer: vk::Buffer,
        size: u64,
        preferred: vk::MemoryPropertyFlags,
    ) -> Result<(*mut u8, vk::DeviceMemory), DecodeError> {
        // SAFETY: a buffer of this device.
        let requirements = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        if requirements.size < size {
            return Err(DecodeError::Unsupported(
                "the driver gives a buffer less memory than its size".to_owned(),
            ));
        }
        let required =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let memory = self.allocate_unowned(&requirements, required, preferred)?;
        let mapped = self.bind_and_map(buffer, memory);
        if mapped.is_err() {
            // SAFETY: memory just allocated from this device, bound to nothing in use.
            unsafe { self.device.free_memory(memory, None) };
        }
        Ok((mapped?, memory))
    }

    fn bind_and_map(
        &self,
        buffer: vk::Buffer,
        memory: vk::DeviceMemory,
    ) -> Result<*mut u8, DecodeError> {
        // SAFETY: memory allocated for this buffer's requirements, so of a type it allows and
        // large enough at offset 0, which meets any alignment; the buffer has no memory yet.
        unsafe { self.device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|e| DecodeError::Vulkan("vkBindBufferMemory", e.as_raw()))?;
        // SAFETY: host-visible memory, not mapped before, mapped whole from offset 0.
        let pointer = unsafe {
            self.device
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
        }
        .map_err(|e| DecodeError::Vulkan("vkMapMemory", e.as_raw()))?;
        Ok(pointer.cast::<u8>())
    }

    /// An image of the decoder's size and picture format (NV12 or P010) with `layers` layers
    /// for `usage`, in device memory, shared between the decode and copy queues where they
    /// differ.
    pub(super) fn image(
        &mut self,
        layers: u32,
        usage: vk::ImageUsageFlags,
    ) -> Result<vk::Image, DecodeError> {
        let [width, height] = self.caps.extent;
        let families = [self.queues.decode_family, self.queues.copy_family];
        let concurrent = families[0] != families[1];
        let device = &self.device;
        let format = self.profile.picture_format();
        let image = self.profile.with(|_, list| {
            let mut info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(layers)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(usage)
                .initial_layout(vk::ImageLayout::UNDEFINED);
            info.p_next = ptr::from_ref(list).cast::<c_void>();
            if concurrent {
                info = info
                    .sharing_mode(vk::SharingMode::CONCURRENT)
                    .queue_family_indices(&families);
            }
            // SAFETY: the picture format with optimal tiling is one the driver offered for these
            // video usages with this profile, which the profile list chained here names
            // (VUID-VkImageCreateInfo-usage-04815), and allows copying from; the extent is
            // within the decoder's sizes; concurrent sharing names two distinct families the
            // device was created with (VUID-VkImageCreateInfo-sharingMode-01420). No allocator.
            unsafe { device.create_image(&info, None) }
        });
        let image = image.map_err(|e| DecodeError::Vulkan("vkCreateImage", e.as_raw()))?;
        self.own(Owned::Image(image));
        // SAFETY: an image of this device, not disjoint.
        let requirements = unsafe { self.device.get_image_memory_requirements(image) };
        let memory = self.allocate(
            &requirements,
            vk::MemoryPropertyFlags::empty(),
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
        // SAFETY: memory allocated for this image's requirements, bound at offset 0; the image
        // has no memory yet.
        unsafe { self.device.bind_image_memory(image, memory, 0) }
            .map_err(|e| DecodeError::Vulkan("vkBindImageMemory", e.as_raw()))?;
        Ok(image)
    }

    /// A 2D view of one layer of a picture image, all planes.
    pub(super) fn view(
        &mut self,
        image: vk::Image,
        layer: u32,
    ) -> Result<vk::ImageView, DecodeError> {
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(self.profile.picture_format())
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: layer,
                layer_count: 1,
            });
        // SAFETY: the image has the layer and the format; the view isn't sampled, so needs no
        // Y'CbCr conversion, and the colour aspect covers every plane of a non-disjoint image.
        let view = unsafe { self.device.create_image_view(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateImageView", e.as_raw()))?;
        self.own(Owned::View(view));
        Ok(view)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let d = &self.device;
        // Unbounded, as destroying anything below needs the device idle and Vulkan has no wait
        // for idle with a time limit; the instance must outlive every device made from it, so
        // leaving the objects instead would not help.
        // SAFETY: waiting for the device to go idle has no valid-usage rule beyond a valid
        // device, and makes every submission finish, so nothing destroyed below is in use. A
        // failure (a lost device) leaves nothing running either.
        let _ = unsafe { d.device_wait_idle() };
        let video = self.video.fp();
        if let Some(processing) = self.processing.as_mut() {
            // SAFETY: the session's device, idle, so nothing submitted is pending.
            unsafe { processing.destroy(d) };
        }
        if self.parameters.handle != vk::VideoSessionParametersKHR::null() {
            // SAFETY: parameters of this device and session, not in use (the device is idle),
            // destroyed once and before the session (in `owned`). No allocator.
            unsafe {
                (video.destroy_video_session_parameters_khr)(
                    d.handle(),
                    self.parameters.handle,
                    std::ptr::null(),
                );
            }
        }
        for b in &self.bitstreams {
            // SAFETY: a buffer and its memory, made from this device for this session, not in
            // use (the device is idle), each destroyed once.
            unsafe {
                d.destroy_buffer(b.mapped.buffer, None);
                d.free_memory(b.memory, None);
            }
        }
        for owned in self.owned.iter().rev() {
            // SAFETY: each handle was created from this device, is destroyed once, after
            // everything created from it (views before images, parameters before sessions,
            // sessions before their memory, as the list is reversed), and with no allocator, as
            // it was created.
            unsafe { owned.destroy(d, video) };
        }
        // SAFETY: every object created from the device was destroyed above
        // (VUID-vkDestroyDevice-device-05137), and its queues are idle.
        unsafe { d.destroy_device(None) };
    }
}
