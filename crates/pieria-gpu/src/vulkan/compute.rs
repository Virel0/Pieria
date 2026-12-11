//! Running the picture shader ([`crate::picture`]) on a device: [`Pipeline`] holds its compute
//! pipeline, the descriptor set naming four storage images (the input's two planes, then the
//! output's), and those images; it records copying a picture in, running the shader and copying
//! the result out into command buffers its owner submits. [`standalone`] owns a device for
//! pictures that come from the host.
//!
//! The planes are images of their own, in formats every plane of NV12 and P010 copies to (8-bit
//! or 16-bit unsigned integers, one or two components), so the shader reads and writes code
//! values exactly and any picture, whatever made it, is copied in the same way.

pub(crate) mod burn;
pub(crate) mod standalone;

use ash::vk;

use super::encoder::memory::memory_type;
use super::{PhysicalDevice, Vulkan};
use crate::decode::DecodeError;
use crate::picture::{Layout, Plan, words};

/// The largest allocation a driver may ask for, for one image; a request for more is refused
/// rather than trusted.
const MAX_DEVICE_ALLOCATION: u64 = 2 << 30;

/// The formats a plane's image has: luma and chroma, 8-bit then 16-bit.
const PLANE_FORMATS: [vk::Format; 4] = [
    vk::Format::R8_UINT,
    vk::Format::R8G8_UINT,
    vk::Format::R16_UINT,
    vk::Format::R16G16_UINT,
];

/// Something a [`Pipeline`] created, destroyed with it.
#[derive(Clone, Copy)]
enum Made {
    Memory(vk::DeviceMemory),
    Image(vk::Image),
    View(vk::ImageView),
    Shader(vk::ShaderModule),
    SetLayout(vk::DescriptorSetLayout),
    Layout(vk::PipelineLayout),
    Pipeline(vk::Pipeline),
    Pool(vk::DescriptorPool),
}

/// One plane's image.
#[derive(Clone, Copy, Default)]
struct Plane {
    image: vk::Image,
    view: vk::ImageView,
    extent: [u32; 2],
}

/// The picture shader's pipeline on one device, with its images.
pub(crate) struct Pipeline {
    made: Vec<Made>,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    set: vk::DescriptorSet,
    /// The input's luma and chroma planes, then the output's.
    planes: [Plane; 4],
    plan: Plan,
}

/// Why `device` can't run the picture shader, if it can't: it needs Vulkan 1.3 with
/// synchronization2, storage images of the extended formats, and the plane formats as storage
/// images that copy both ways.
pub(in crate::vulkan) fn unsuitable(
    vulkan: &Vulkan,
    device: &PhysicalDevice,
) -> Option<&'static str> {
    if device.properties.api_version < vk::API_VERSION_1_3 {
        return Some("the device lacks Vulkan 1.3");
    }
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut vulkan_13);
    // SAFETY: the device is Vulkan 1.3, so the 1.1 query may be used and the 1.3 features
    // structure chained; both have their sType set and live until the call returns.
    unsafe {
        vulkan
            .instance
            .get_physical_device_features2(device.handle, &mut features)
    };
    let extended = features.features.shader_storage_image_extended_formats;
    let synchronization2 = vulkan_13.synchronization2;
    if extended != vk::TRUE || synchronization2 != vk::TRUE {
        return Some("the device lacks synchronization2 or extended storage image formats");
    }
    let needed = vk::FormatFeatureFlags::STORAGE_IMAGE
        | vk::FormatFeatureFlags::TRANSFER_SRC
        | vk::FormatFeatureFlags::TRANSFER_DST;
    let all = PLANE_FORMATS.iter().all(|&format| {
        // SAFETY: a physical device of this instance and a format Vulkan defines.
        let p = unsafe {
            vulkan
                .instance
                .get_physical_device_format_properties(device.handle, format)
        };
        p.optimal_tiling_features.contains(needed)
    });
    (!all).then_some("the device can't use 8 and 16-bit planes as storage images")
}

/// The image formats of a layout's luma and chroma planes.
fn plane_formats(layout: &Layout) -> [vk::Format; 2] {
    if layout.bit_depth > 8 {
        [vk::Format::R16_UINT, vk::Format::R16G16_UINT]
    } else {
        [vk::Format::R8_UINT, vk::Format::R8G8_UINT]
    }
}

/// The byte offset of a picture's chroma plane in a buffer holding it, after its luma plane
/// rounded up to 4 bytes, as copies from any queue need.
pub(crate) fn chroma_offset(layout: &Layout) -> u64 {
    let [w, h] = layout.size.map(u64::from);
    (w * h * layout.sample_bytes()).next_multiple_of(4)
}

/// The bytes of a buffer holding a picture with [`chroma_offset`]'s padding.
pub(crate) fn padded_bytes(layout: &Layout) -> u64 {
    let [cw, ch] = layout.chroma_size().map(u64::from);
    chroma_offset(layout) + cw * ch * 2 * layout.sample_bytes()
}

impl Pipeline {
    /// Creates the pipeline and its images on `device`, whose memory types are `memory`, for
    /// `plan`. The device must be one [`unsuitable`] found nothing against, created with
    /// synchronization2 and `shaderStorageImageExtendedFormats` on.
    pub(crate) fn new(
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        plan: Plan,
    ) -> Result<Self, DecodeError> {
        let mut pipeline = Self {
            made: Vec::new(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            set: vk::DescriptorSet::null(),
            planes: [Plane::default(); 4],
            plan,
        };
        match pipeline.create(device, memory) {
            Ok(()) => Ok(pipeline),
            Err(e) => {
                // SAFETY: nothing made was used: no command buffer recorded with it.
                unsafe { pipeline.destroy(device) };
                Err(e)
            }
        }
    }

    fn create(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
    ) -> Result<(), DecodeError> {
        let set_layout = self.create_layouts(device)?;
        self.create_pipeline(device)?;
        let [input, output] = [self.plan.input, self.plan.output];
        let input_usage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_DST;
        let output_usage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_SRC;
        let [luma, chroma] = plane_formats(&input);
        self.planes[0] = self.plane(device, memory, luma, input.size, input_usage)?;
        self.planes[1] = self.plane(device, memory, chroma, input.chroma_size(), input_usage)?;
        let [luma, chroma] = plane_formats(&output);
        self.planes[2] = self.plane(device, memory, luma, output.size, output_usage)?;
        self.planes[3] = self.plane(device, memory, chroma, output.chroma_size(), output_usage)?;
        self.create_set(device, set_layout)
    }

    /// The descriptor set layout (four storage images) and the pipeline layout (that set and
    /// the push constants).
    fn create_layouts(
        &mut self,
        device: &ash::Device,
    ) -> Result<vk::DescriptorSetLayout, DecodeError> {
        let bindings: Vec<vk::DescriptorSetLayoutBinding<'_>> = (0..4)
            .map(|binding| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            })
            .collect();
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: four distinct bindings of one storage image each, for the compute stage
        // (VUID-VkDescriptorSetLayoutCreateInfo-binding-00279). No allocator.
        let set_layout = unsafe { device.create_descriptor_set_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateDescriptorSetLayout", e.as_raw()))?;
        self.made.push(Made::SetLayout(set_layout));
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .offset(0)
            .size(u32::try_from(self.plan.push.len()).unwrap_or(0))];
        let layouts = [set_layout];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: one set layout of this device; one push constant range for the compute stage
        // whose size (16 or 32 bytes) is a non-zero multiple of 4 within the 128 bytes every
        // device offers (VUID-VkPushConstantRange-size-00296, -00297, -00298).
        let layout = unsafe { device.create_pipeline_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreatePipelineLayout", e.as_raw()))?;
        self.made.push(Made::Layout(layout));
        self.layout = layout;
        Ok(set_layout)
    }

    /// The shader module and the compute pipeline, specialized as the plan says.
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
        // constant ID the shader declares, 4 bytes within `data` (booleans as VkBool32, the
        // others 32-bit) (VUID-VkSpecializationInfo-offset-00773); the layout holds the set and
        // push constants the shader uses. No pipeline cache, no allocator.
        let pipelines =
            unsafe { device.create_compute_pipelines(vk::PipelineCache::null(), &info, None) }
                .map_err(|(_, e)| DecodeError::Vulkan("vkCreateComputePipelines", e.as_raw()))?;
        let pipeline = pipelines.first().copied().unwrap_or_default();
        self.made.push(Made::Pipeline(pipeline));
        self.pipeline = pipeline;
        Ok(())
    }

    /// An image for one plane, in device memory, with a view of it.
    fn plane(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        format: vk::Format,
        [width, height]: [u32; 2],
        usage: vk::ImageUsageFlags,
    ) -> Result<Plane, DecodeError> {
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: a format whose optimal tiling the device offers for storage and copies
        // (`unsuitable`), an extent from 1x1 to 16384x16384, which every Vulkan 1.3 device's
        // 2D image limit allows; one level, one layer. No allocator.
        let image = unsafe { device.create_image(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateImage", e.as_raw()))?;
        self.made.push(Made::Image(image));
        // SAFETY: an image of this device, not disjoint.
        let requirements = unsafe { device.get_image_memory_requirements(image) };
        if requirements.size == 0 || requirements.size > MAX_DEVICE_ALLOCATION {
            return Err(DecodeError::Unsupported(format!(
                "the driver asks for {} bytes for one plane",
                requirements.size
            )));
        }
        let count = usize::try_from(memory.memory_type_count).unwrap_or(0);
        let types = memory.memory_types.get(..count).unwrap_or(&[]);
        let index = memory_type(
            types,
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::empty(),
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
        .ok_or_else(|| DecodeError::Unsupported("no memory type suits a plane".to_owned()))?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        // SAFETY: a size that isn't zero, of a type the device lists and the image allows.
        let bound = unsafe { device.allocate_memory(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateMemory", e.as_raw()))?;
        self.made.push(Made::Memory(bound));
        // SAFETY: memory allocated for this image's requirements, bound at offset 0; the image
        // has no memory yet.
        unsafe { device.bind_image_memory(image, bound, 0) }
            .map_err(|e| DecodeError::Vulkan("vkBindImageMemory", e.as_raw()))?;
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format)
            .subresource_range(colour_range());
        // SAFETY: a 2D view of the image's one level and layer, in its own format.
        let view = unsafe { device.create_image_view(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateImageView", e.as_raw()))?;
        self.made.push(Made::View(view));
        Ok(Plane {
            image,
            view,
            extent: [width, height],
        })
    }

    /// A descriptor pool for the one set, the set, and the set naming the four planes.
    fn create_set(
        &mut self,
        device: &ash::Device,
        set_layout: vk::DescriptorSetLayout,
    ) -> Result<(), DecodeError> {
        let sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_IMAGE,
            descriptor_count: 4,
        }];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&sizes);
        // SAFETY: one set of four storage images; no allocator.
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
        let images: Vec<[vk::DescriptorImageInfo; 1]> = self
            .planes
            .iter()
            .map(|p| {
                [vk::DescriptorImageInfo::default()
                    .image_view(p.view)
                    .image_layout(vk::ImageLayout::GENERAL)]
            })
            .collect();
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
        // SAFETY: each write names a binding of the set's layout, of its type, with a view of an
        // image made with STORAGE usage, used in the GENERAL layout; the set isn't in use.
        unsafe { device.update_descriptor_sets(&writes, &[]) };
        Ok(())
    }

    /// The plan the pipeline carries out.
    pub(crate) fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Destroys everything the pipeline made.
    ///
    /// # Safety
    ///
    /// `device` is the one it was made on, and no submission using it is pending; it isn't
    /// used again.
    pub(crate) unsafe fn destroy(&mut self, device: &ash::Device) {
        // SAFETY: as the caller promises.
        unsafe { destroy_made(device, &mut self.made) };
    }

    /// Views of the output's luma and chroma planes, as the shader writes them.
    pub(crate) fn output_views(&self) -> [vk::ImageView; 2] {
        [self.planes[2].view, self.planes[3].view]
    }
}

/// Destroys everything in `made`, last made first.
///
/// # Safety
///
/// Each was made from `device` with no allocator, and none is in use or used again.
unsafe fn destroy_made(device: &ash::Device, made: &mut Vec<Made>) {
    for made in made.drain(..).rev() {
        // SAFETY: each was created from `device` with no allocator, once, and nothing made
        // after it (views after images, the pipeline after its layout) is left, as the list
        // is reversed; the caller promises none is in use. The descriptor set goes with its
        // pool.
        unsafe {
            match made {
                Made::Memory(h) => device.free_memory(h, None),
                Made::Image(h) => device.destroy_image(h, None),
                Made::View(h) => device.destroy_image_view(h, None),
                Made::Shader(h) => device.destroy_shader_module(h, None),
                Made::SetLayout(h) => device.destroy_descriptor_set_layout(h, None),
                Made::Layout(h) => device.destroy_pipeline_layout(h, None),
                Made::Pipeline(h) => device.destroy_pipeline(h, None),
                Made::Pool(h) => device.destroy_descriptor_pool(h, None),
            }
        }
    }
}

/// The colour aspect of an image's one level and layer.
fn colour_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}

/// A barrier moving `image` from `old` to `new`, after `src` work and before `dst` work.
fn barrier(
    image: vk::Image,
    (old, new): (vk::ImageLayout, vk::ImageLayout),
    (src_stage, src_access): (vk::PipelineStageFlags2, vk::AccessFlags2),
    (dst_stage, dst_access): (vk::PipelineStageFlags2, vk::AccessFlags2),
) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default()
        .src_stage_mask(src_stage)
        .src_access_mask(src_access)
        .dst_stage_mask(dst_stage)
        .dst_access_mask(dst_access)
        .old_layout(old)
        .new_layout(new)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(colour_range())
}

pub(crate) mod record;

#[cfg(test)]
mod tests;
