//! Running the composite shader ([`crate::picture::burn`]) after the picture shader, on its
//! output planes: [`Overlay`] holds the compute pipeline, its descriptor set (the two output
//! planes, the picture's data and the atlas), the atlas and data buffers in device memory, and
//! a host-visible staging buffer for each picture that may be in flight at once.
//!
//! Each picture's bitmaps are packed on the host ([`Atlas`]), its data and the bitmaps the atlas
//! lacks written to that picture's staging buffer, and copied into the device buffers at the
//! start of its command buffer. Pictures are submitted to one queue in order, so a barrier there
//! (the shader's reads before, the copies after) keeps a later picture's copies from overwriting
//! what an earlier one is still reading. Growing a device buffer needs the GPU idle, which the
//! owner waits for when [`Overlay::needs_room`] says so.

mod record;

use std::ptr;

use ash::vk;
use pieria_core::Limits;

pub(crate) use record::Staged;

use super::{MAX_DEVICE_ALLOCATION, Made, Pipeline};
use crate::decode::DecodeError;
use crate::picture::burn::{self, Atlas, Packed, Plan, Target};
use crate::picture::words;
use crate::vulkan::encoder::memory::memory_type;

/// The size of the push constants (`composite.comp`'s `Work`): eight words.
const PUSH_BYTES: u32 = 32;

/// The fewest bytes a device or staging buffer is made with, so small pictures' data doesn't
/// make it grow picture after picture.
const MIN_BUFFER: u64 = 1 << 16;

/// A buffer and its memory; mapped (`pointer` not null) where it is host-visible.
#[derive(Clone, Copy)]
pub(super) struct Buffer {
    pub(super) buffer: vk::Buffer,
    pub(super) memory: vk::DeviceMemory,
    pub(super) pointer: *mut u8,
    pub(super) size: u64,
}

impl Buffer {
    pub(super) const NONE: Self = Self {
        buffer: vk::Buffer::null(),
        memory: vk::DeviceMemory::null(),
        pointer: ptr::null_mut(),
        size: 0,
    };
}

/// The composite shader's pipeline on one device, with its buffers, for one [`Pipeline`]'s
/// output planes.
pub(crate) struct Overlay {
    made: Vec<Made>,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    set: vk::DescriptorSet,
    atlas: Buffer,
    data: Buffer,
    /// One for each picture that may be in flight, by the number its owner gives it.
    staging: Vec<Buffer>,
    packer: Atlas,
    plan: Plan,
    /// The device's `maxStorageBufferRange`: the most a storage buffer bound whole may hold.
    max_range: u64,
}

impl Overlay {
    /// Creates the pipeline for `pipeline`'s output planes, whose bitmaps' colours turn into
    /// Y'CbCr as `target` says, with `slots` staging buffers (made when first needed). The device
    /// is `pipeline`'s, which [`super::unsuitable`] found nothing against, and `max_range` its
    /// `maxStorageBufferRange`. The atlas and a picture's data are bounded by `limits`, raised
    /// for large pictures ([`burn::limits_for`]).
    pub(crate) fn new(
        device: &ash::Device,
        pipeline: &Pipeline,
        target: Target,
        (slots, max_range): (usize, u64),
        limits: &Limits,
    ) -> Result<Self, DecodeError> {
        let mut overlay = Self {
            made: Vec::new(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            set: vk::DescriptorSet::null(),
            atlas: Buffer::NONE,
            data: Buffer::NONE,
            staging: vec![Buffer::NONE; slots],
            packer: Atlas::new(&burn::limits_for(&pipeline.plan().output, limits)),
            plan: burn::plan(pipeline.plan(), target)?,
            max_range,
        };
        match overlay.create(device, pipeline) {
            Ok(()) => Ok(overlay),
            Err(e) => {
                // SAFETY: nothing made was used: no command buffer recorded with it.
                unsafe { overlay.destroy(device) };
                Err(e)
            }
        }
    }

    fn create(&mut self, device: &ash::Device, pipeline: &Pipeline) -> Result<(), DecodeError> {
        let image = |binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let buffer = |binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [image(0), image(1), buffer(2), buffer(3)];
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: four distinct bindings of one descriptor each, for the compute stage
        // (VUID-VkDescriptorSetLayoutCreateInfo-binding-00279). No allocator.
        let set_layout = unsafe { device.create_descriptor_set_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateDescriptorSetLayout", e.as_raw()))?;
        self.made.push(Made::SetLayout(set_layout));
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .offset(0)
            .size(PUSH_BYTES)];
        let layouts = [set_layout];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: one set layout of this device; one push constant range of 32 bytes for the
        // compute stage, within the 128 every device offers (VUID-VkPushConstantRange-size-00298).
        self.layout = unsafe { device.create_pipeline_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreatePipelineLayout", e.as_raw()))?;
        self.made.push(Made::Layout(self.layout));
        self.create_pipeline(device)?;
        self.create_set(device, set_layout, pipeline.output_views())
    }

    /// The shader module and the compute pipeline, specialized with the plan's constants.
    fn create_pipeline(&mut self, device: &ash::Device) -> Result<(), DecodeError> {
        let code = words(self.plan.shader).ok_or(DecodeError::Internal("a shader not SPIR-V"))?;
        let info = vk::ShaderModuleCreateInfo::default().code(&code);
        // SAFETY: SPIR-V words starting with the magic number, compiled for Vulkan 1.3 and
        // checked by spirv-val when built (VUID-VkShaderModuleCreateInfo-pCode-08737).
        let module = unsafe { device.create_shader_module(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateShaderModule", e.as_raw()))?;
        self.made.push(Made::Shader(module));
        let entries: Vec<vk::SpecializationMapEntry> = (0u32..)
            .zip(&self.plan.constants)
            .map(|(id, _)| vk::SpecializationMapEntry {
                constant_id: id,
                offset: id * 4,
                size: 4,
            })
            .collect();
        let data: Vec<u8> = self
            .plan
            .constants
            .iter()
            .flat_map(|c| c.to_ne_bytes())
            .collect();
        let specialization = vk::SpecializationInfo::default()
            .map_entries(&entries)
            .data(&data);
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(module)
            .name(c"main")
            .specialization_info(&specialization);
        let info = [vk::ComputePipelineCreateInfo::default()
            .stage(stage)
            .layout(self.layout)];
        // SAFETY: the module's entry point `main` is a compute shader; each map entry gives a
        // constant ID the shader declares (each 32 bits: floats, and the `uint` HDR mode at
        // ID 12), 4 bytes within `data`
        // (VUID-VkSpecializationInfo-offset-00773); the layout holds the set and push constants
        // the shader uses. No pipeline cache, no allocator.
        let pipelines =
            unsafe { device.create_compute_pipelines(vk::PipelineCache::null(), &info, None) }
                .map_err(|(_, e)| DecodeError::Vulkan("vkCreateComputePipelines", e.as_raw()))?;
        self.pipeline = pipelines.first().copied().unwrap_or_default();
        self.made.push(Made::Pipeline(self.pipeline));
        Ok(())
    }

    /// A descriptor pool for the one set, the set, and the set naming the output planes; the
    /// buffers are named once they're made.
    fn create_set(
        &mut self,
        device: &ash::Device,
        set_layout: vk::DescriptorSetLayout,
        views: [vk::ImageView; 2],
    ) -> Result<(), DecodeError> {
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_IMAGE,
                descriptor_count: 2,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 2,
            },
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&sizes);
        // SAFETY: one set of two storage images and two storage buffers; no allocator.
        let pool = unsafe { device.create_descriptor_pool(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateDescriptorPool", e.as_raw()))?;
        self.made.push(Made::Pool(pool));
        let layouts = [set_layout];
        let info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&layouts);
        // SAFETY: a pool with room for the set, a layout of this device.
        let sets = unsafe { device.allocate_descriptor_sets(&info) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateDescriptorSets", e.as_raw()))?;
        self.set = sets.first().copied().unwrap_or_default();
        let images = views.map(|view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)]
        });
        let writes: Vec<vk::WriteDescriptorSet<'_>> = (0u32..)
            .zip(&images)
            .map(|(binding, info)| {
                vk::WriteDescriptorSet::default()
                    .dst_set(self.set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(info)
            })
            .collect();
        // SAFETY: each write names a storage image binding of the set's layout, with a view of
        // an output plane made with STORAGE usage, used in the GENERAL layout; the set isn't in
        // use.
        unsafe { device.update_descriptor_sets(&writes, &[]) };
        Ok(())
    }

    /// The size of the pictures it lays bitmaps over.
    pub(crate) fn size(&self) -> [u32; 2] {
        self.plan.output.size
    }

    /// Packs `bitmaps` for the next picture ([`Atlas::pack`]); `None` if none shows.
    pub(crate) fn pack(&mut self, bitmaps: &[burn::Bitmap]) -> Result<Option<Packed>, DecodeError> {
        self.packer.pack(bitmaps, self.plan.output.size)
    }

    /// Whether the device buffers must grow for `packed`, which needs the GPU idle first.
    pub(crate) fn needs_room(&self, packed: &Packed) -> bool {
        self.atlas.size < packed.capacity * 4 || self.data.size < packed.words.len() as u64 * 4
    }

    /// Makes the device buffers large enough for `packed`, naming them in the descriptor set.
    ///
    /// # Safety
    ///
    /// Nothing submitted that uses the overlay is pending: the GPU is idle.
    pub(crate) unsafe fn make_room(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        packed: &Packed,
    ) -> Result<(), DecodeError> {
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST;
        let [atlas, data] = room(packed, self.max_range)?;
        if self.atlas.size < packed.capacity * 4 {
            // SAFETY: the old buffer isn't in use (the caller's promise).
            unsafe { free(device, &self.atlas) };
            self.atlas = Buffer::NONE;
            self.atlas = buffer(device, memory, atlas, usage, false)?;
        }
        if self.data.size < packed.words.len() as u64 * 4 {
            // SAFETY: as above.
            unsafe { free(device, &self.data) };
            self.data = Buffer::NONE;
            self.data = buffer(device, memory, data, usage, false)?;
        }
        let infos = [self.data, self.atlas].map(|b| {
            [vk::DescriptorBufferInfo::default()
                .buffer(b.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)]
        });
        let writes: Vec<vk::WriteDescriptorSet<'_>> = (2u32..)
            .zip(&infos)
            .map(|(binding, info)| {
                vk::WriteDescriptorSet::default()
                    .dst_set(self.set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(info)
            })
            .collect();
        // SAFETY: each write names a storage buffer binding of the set's layout, with a whole
        // buffer made with STORAGE_BUFFER usage; the set isn't in use (the caller's promise).
        unsafe { device.update_descriptor_sets(&writes, &[]) };
        Ok(())
    }

    /// Destroys everything the overlay made.
    ///
    /// # Safety
    ///
    /// `device` is the one it was made on, and no submission using it is pending; it isn't
    /// used again.
    pub(crate) unsafe fn destroy(&mut self, device: &ash::Device) {
        for b in self.staging.drain(..).chain([self.atlas, self.data]) {
            // SAFETY: buffers of this device or null, not in use (the caller's promise).
            unsafe { free(device, &b) };
        }
        (self.atlas, self.data) = (Buffer::NONE, Buffer::NONE);
        // SAFETY: as the caller promises; `Pipeline::destroy`'s reasoning holds for these.
        unsafe { super::destroy_made(device, &mut self.made) };
    }
}

/// The bytes to make the atlas and the data buffer with for `packed`: the atlas as large as its
/// capacity, the data rounded up to a power of two, each at least [`MIN_BUFFER`]. Refused
/// where either passes `max_range`, the device's `maxStorageBufferRange`, as each is bound
/// whole.
pub(super) fn room(packed: &Packed, max_range: u64) -> Result<[u64; 2], DecodeError> {
    let atlas = (packed.capacity * 4).max(MIN_BUFFER);
    let data = (packed.words.len() as u64 * 4)
        .next_power_of_two()
        .max(MIN_BUFFER);
    if atlas.max(data) > max_range {
        return Err(DecodeError::Unsupported(format!(
            "subtitle bitmaps needing a {} byte buffer, past the device's {max_range}",
            atlas.max(data)
        )));
    }
    Ok([atlas, data])
}

/// A buffer of `size` bytes for `usage`: in host-visible, coherent memory, mapped, if `host`;
/// else in device memory.
pub(super) fn buffer(
    device: &ash::Device,
    memory: &vk::PhysicalDeviceMemoryProperties,
    size: u64,
    usage: vk::BufferUsageFlags,
    host: bool,
) -> Result<Buffer, DecodeError> {
    let info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    // SAFETY: a size that isn't zero; no allocator.
    let made = unsafe { device.create_buffer(&info, None) }
        .map_err(|e| DecodeError::Vulkan("vkCreateBuffer", e.as_raw()))?;
    let mut b = Buffer {
        buffer: made,
        ..Buffer::NONE
    };
    let bound = bind(device, memory, &mut b, size, host);
    if bound.is_err() {
        // SAFETY: made from this device just now, not in use; its memory, if any, too.
        unsafe { free(device, &b) };
    }
    bound.map(|()| b)
}

/// Allocates and binds memory for `b`, mapping it if `host`.
fn bind(
    device: &ash::Device,
    memory: &vk::PhysicalDeviceMemoryProperties,
    b: &mut Buffer,
    size: u64,
    host: bool,
) -> Result<(), DecodeError> {
    // SAFETY: a buffer of this device.
    let requirements = unsafe { device.get_buffer_memory_requirements(b.buffer) };
    if requirements.size < size || requirements.size > MAX_DEVICE_ALLOCATION {
        return Err(DecodeError::Unsupported(format!(
            "the driver asks for {} bytes for a {size}-byte buffer",
            requirements.size
        )));
    }
    let count = usize::try_from(memory.memory_type_count).unwrap_or(0);
    let types = memory.memory_types.get(..count).unwrap_or(&[]);
    let (required, preferred) = if host {
        let flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        (flags, vk::MemoryPropertyFlags::empty())
    } else {
        let flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        (vk::MemoryPropertyFlags::empty(), flags)
    };
    let index = memory_type(types, requirements.memory_type_bits, required, preferred)
        .ok_or_else(|| DecodeError::Unsupported("no memory type suits a buffer".to_owned()))?;
    let info = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(index);
    // SAFETY: a size that isn't zero, of a type the device lists and the buffer allows.
    b.memory = unsafe { device.allocate_memory(&info, None) }
        .map_err(|e| DecodeError::Vulkan("vkAllocateMemory", e.as_raw()))?;
    // SAFETY: memory allocated for this buffer's requirements, bound at offset 0.
    unsafe { device.bind_buffer_memory(b.buffer, b.memory, 0) }
        .map_err(|e| DecodeError::Vulkan("vkBindBufferMemory", e.as_raw()))?;
    if host {
        // SAFETY: host-visible memory, not mapped before, mapped whole.
        let pointer =
            unsafe { device.map_memory(b.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) }
                .map_err(|e| DecodeError::Vulkan("vkMapMemory", e.as_raw()))?;
        b.pointer = pointer.cast::<u8>();
    }
    b.size = size;
    Ok(())
}

/// Destroys a buffer and frees its memory (which unmaps it).
///
/// # Safety
///
/// Both are `device`'s (or null), not in use, and not used again.
pub(super) unsafe fn free(device: &ash::Device, b: &Buffer) {
    // SAFETY: as the caller promises; null handles are ignored.
    unsafe {
        device.destroy_buffer(b.buffer, None);
        device.free_memory(b.memory, None);
    }
}

#[cfg(test)]
mod tests;
