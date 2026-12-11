//! The descriptors both passes of the picture shader share: the sampler the first reads the
//! input's planes with, the set layout and pipeline layout, and the set naming the planes and
//! the intermediate buffer.

use ash::vk;

use super::{Made, Pipeline};
use crate::decode::DecodeError;
use crate::picture::PUSH_BYTES;

impl Pipeline {
    /// The sampler `across.comp` reads the input's planes with: nearest samples (the planes'
    /// unsigned integer formats can't be filtered, and gathers don't filter), coordinates
    /// clamped to the edge, so samples past an edge repeat it.
    pub(super) fn create_sampler(
        &mut self,
        device: &ash::Device,
    ) -> Result<vk::Sampler, DecodeError> {
        let edge = vk::SamplerAddressMode::CLAMP_TO_EDGE;
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(edge)
            .address_mode_v(edge)
            .address_mode_w(edge)
            .max_lod(0.0);
        // SAFETY: nearest filtering, which integer formats allow; no anisotropy, no compare,
        // normalised coordinates. No allocator.
        let sampler = unsafe { device.create_sampler(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateSampler", e.as_raw()))?;
        self.made.push(Made::Sampler(sampler));
        Ok(sampler)
    }

    /// The descriptor set layout (two sampled images, two storage images and a storage buffer)
    /// and the pipeline layout (that set and the push constants), which both passes share.
    pub(super) fn create_layouts(
        &mut self,
        device: &ash::Device,
    ) -> Result<vk::DescriptorSetLayout, DecodeError> {
        let bindings: Vec<vk::DescriptorSetLayoutBinding<'_>> = (0..5)
            .map(|binding| {
                let kind = match binding {
                    0 | 1 => vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                    2 | 3 => vk::DescriptorType::STORAGE_IMAGE,
                    _ => vk::DescriptorType::STORAGE_BUFFER,
                };
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(kind)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            })
            .collect();
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: five distinct bindings of one descriptor each, for the compute stage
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
        // SAFETY: one set layout of this device; one push constant range for the compute stage
        // whose size (72 bytes) is a non-zero multiple of 4 within the 128 bytes every device
        // offers (VUID-VkPushConstantRange-size-00296, -00297, -00298).
        let layout = unsafe { device.create_pipeline_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreatePipelineLayout", e.as_raw()))?;
        self.made.push(Made::Layout(layout));
        self.layout = layout;
        Ok(set_layout)
    }

    /// A descriptor pool for the one set, the set, and the set naming the four planes (the
    /// input's with `sampler`) and the intermediate buffer.
    pub(super) fn create_set(
        &mut self,
        device: &ash::Device,
        set_layout: vk::DescriptorSetLayout,
        sampler: vk::Sampler,
    ) -> Result<(), DecodeError> {
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                descriptor_count: 2,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_IMAGE,
                descriptor_count: 2,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 1,
            },
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&sizes);
        // SAFETY: one set of two sampled images, two storage images and a storage buffer; no
        // allocator.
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
            .zip([sampler, sampler, vk::Sampler::null(), vk::Sampler::null()])
            .map(|(p, sampler)| {
                [vk::DescriptorImageInfo::default()
                    .sampler(sampler)
                    .image_view(p.view)
                    .image_layout(vk::ImageLayout::GENERAL)]
            })
            .collect();
        let mut writes: Vec<vk::WriteDescriptorSet<'_>> = (0u32..)
            .zip(&images)
            .map(|(binding, info)| {
                let kind = if binding < 2 {
                    vk::DescriptorType::COMBINED_IMAGE_SAMPLER
                } else {
                    vk::DescriptorType::STORAGE_IMAGE
                };
                vk::WriteDescriptorSet::default()
                    .dst_set(self.set)
                    .dst_binding(binding)
                    .descriptor_type(kind)
                    .image_info(info)
            })
            .collect();
        let mid = [vk::DescriptorBufferInfo::default()
            .buffer(self.mid)
            .offset(0)
            .range(vk::WHOLE_SIZE)];
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(self.set)
                .dst_binding(4)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&mid),
        );
        // SAFETY: each write names a binding of the set's layout, of its type: the sampler and a
        // view of an image made with SAMPLED usage, or a view of one made with STORAGE usage,
        // each used in the GENERAL layout, or the whole intermediate
        // buffer, made with STORAGE_BUFFER usage and no larger than every device's
        // `maxStorageBufferRange` (`picture::passes::MID_LIMIT`); the set isn't in use.
        unsafe { device.update_descriptor_sets(&writes, &[]) };
        Ok(())
    }
}
