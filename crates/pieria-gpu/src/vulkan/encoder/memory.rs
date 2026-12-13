//! Device memory, buffers and images for the encoder: each allocation's size bounded before it's
//! made, and each object recorded so the encoder's Drop frees it.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::{Encoder, Owned};
use crate::encode::EncodeError;

/// The largest allocation a driver may ask for, for one object or binding; a request for more
/// is refused rather than trusted.
const MAX_DEVICE_ALLOCATION: u64 = 2 << 30;

/// The first memory type among `types` that `bits` allows and that has every flag of
/// `required`, preferring one that also has `preferred`.
pub(in crate::vulkan) fn memory_type(
    types: &[vk::MemoryType],
    bits: u32,
    required: vk::MemoryPropertyFlags,
    preferred: vk::MemoryPropertyFlags,
) -> Option<u32> {
    let allowed = |&(i, t): &(u32, &vk::MemoryType)| {
        i < 32 && bits & (1 << i) != 0 && t.property_flags.contains(required)
    };
    let candidates = || (0u32..).zip(types).filter(allowed);
    candidates()
        .find(|(_, t)| t.property_flags.contains(preferred))
        .or_else(|| candidates().next())
        .map(|(i, _)| i)
}

/// A host-visible buffer, mapped for as long as the encoder lives.
#[derive(Clone, Copy)]
pub(super) struct Mapped {
    pub(super) buffer: vk::Buffer,
    pub(super) pointer: *mut u8,
    pub(super) size: u64,
}

impl Encoder<'_> {
    /// Allocates memory for `requirements` from a type with `required` flags, preferring
    /// `preferred` ones.
    pub(super) fn allocate(
        &mut self,
        requirements: &vk::MemoryRequirements,
        required: vk::MemoryPropertyFlags,
        preferred: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory, EncodeError> {
        if requirements.size == 0 || requirements.size > MAX_DEVICE_ALLOCATION {
            return Err(EncodeError::Unsupported(format!(
                "the driver asks for {} bytes for one object",
                requirements.size
            )));
        }
        let count = usize::try_from(self.memory.memory_type_count).unwrap_or(0);
        let types = self.memory.memory_types.get(..count).unwrap_or(&[]);
        let index = memory_type(types, requirements.memory_type_bits, required, preferred)
            .ok_or_else(|| {
                EncodeError::Unsupported("no memory type suits the encoder's data".to_owned())
            })?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        // SAFETY: the size isn't zero and the type is one the device lists and the object's
        // requirements allow (VUID-vkAllocateMemory-pAllocateInfo-01714). No allocator.
        let memory = unsafe { self.device.allocate_memory(&info, None) }
            .map_err(|e| EncodeError::Vulkan("vkAllocateMemory", e.as_raw()))?;
        self.own(Owned::Memory(memory));
        Ok(memory)
    }

    /// A buffer of `size` bytes for `usage`, in host-visible, coherent memory mapped for the
    /// encoder's life, preferring cached memory when `read_back`. Buffers the encoder writes
    /// name the profile, as video buffers must.
    pub(super) fn mapped_buffer(
        &mut self,
        size: u64,
        usage: vk::BufferUsageFlags,
        read_back: bool,
    ) -> Result<Mapped, EncodeError> {
        let video = usage.contains(vk::BufferUsageFlags::VIDEO_ENCODE_DST_KHR);
        let device = &self.device;
        let buffer = self.profile.with(|_, list| {
            let info = vk::BufferCreateInfo {
                p_next: if video {
                    ptr::from_ref(list).cast::<c_void>()
                } else {
                    ptr::null()
                },
                size,
                usage,
                sharing_mode: vk::SharingMode::EXCLUSIVE,
                ..Default::default()
            };
            // SAFETY: the size isn't zero; a video encode buffer chains the profile list with
            // the encoder's one encode profile (VUID-VkBufferCreateInfo-usage-04814), which
            // lives until the call returns. No allocator.
            unsafe { device.create_buffer(&info, None) }
        });
        let buffer = buffer.map_err(|e| EncodeError::Vulkan("vkCreateBuffer", e.as_raw()))?;
        self.own(Owned::Buffer(buffer));
        // SAFETY: a buffer of this device.
        let requirements = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        if requirements.size < size {
            return Err(EncodeError::Output("a buffer smaller than its size"));
        }
        let required =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let preferred = if read_back {
            vk::MemoryPropertyFlags::HOST_CACHED
        } else {
            vk::MemoryPropertyFlags::empty()
        };
        let memory = self.allocate(&requirements, required, preferred)?;
        // SAFETY: memory allocated for this buffer's requirements, so of a type it allows and
        // large enough at offset 0, which meets any alignment; the buffer has no memory yet.
        unsafe { self.device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|e| EncodeError::Vulkan("vkBindBufferMemory", e.as_raw()))?;
        // SAFETY: host-visible memory, not mapped before, mapped whole from offset 0.
        let pointer = unsafe {
            self.device
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
        }
        .map_err(|e| EncodeError::Vulkan("vkMapMemory", e.as_raw()))?;
        Ok(Mapped {
            buffer,
            pointer: pointer.cast::<u8>(),
            size,
        })
    }

    /// An image in the profile's format (NV12 or P010) of the planned size with `layers` layers
    /// for `usage`, in device memory, shared between the transfer and encode queues if `shared`
    /// and they differ.
    pub(super) fn image(
        &mut self,
        layers: u32,
        usage: vk::ImageUsageFlags,
        shared: bool,
    ) -> Result<vk::Image, EncodeError> {
        let [width, height] = self.plan.coded_extent;
        let format = self.profile.format();
        let families = [self.queues.transfer_family, self.queues.encode_family];
        let concurrent = shared && families[0] != families[1];
        let device = &self.device;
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
            // SAFETY: the profile's format with optimal tiling is one the driver offered for
            // these video usages with this profile, which the profile list chained here names
            // (VUID-VkImageCreateInfo-usage-04815); the extent is within the encoder's sizes
            // and the format's limits; concurrent sharing names two distinct families the
            // device was created with (VUID-VkImageCreateInfo-sharingMode-01420). No allocator.
            unsafe { device.create_image(&info, None) }
        });
        let image = image.map_err(|e| EncodeError::Vulkan("vkCreateImage", e.as_raw()))?;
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
            .map_err(|e| EncodeError::Vulkan("vkBindImageMemory", e.as_raw()))?;
        Ok(image)
    }

    /// A 2D view of one layer of an NV12 or P010 image, all planes.
    pub(super) fn view(
        &mut self,
        image: vk::Image,
        layer: u32,
    ) -> Result<vk::ImageView, EncodeError> {
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(self.profile.format())
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: layer,
                layer_count: 1,
            });
        // SAFETY: the image has the layer and the format; the view isn't sampled, so needs no
        // Y'CbCr conversion (VUID-VkImageViewCreateInfo-format-06415 applies to sampled views
        // only), and the colour aspect covers every plane of a non-disjoint image.
        let view = unsafe { self.device.create_image_view(&info, None) }
            .map_err(|e| EncodeError::Vulkan("vkCreateImageView", e.as_raw()))?;
        self.own(Owned::View(view));
        Ok(view)
    }
}
