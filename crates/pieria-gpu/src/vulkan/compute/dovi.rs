//! Dolby Vision profile 5's pass on a device (the `dolby-vision-5` feature): [`Dovi`] holds
//! `dovi5.comp`'s two pipelines, the composed planes between them, and a parameter buffer and
//! descriptor set for each picture that may be in flight. It runs on a [`Pipeline`]'s input
//! planes after a picture is copied in and before the picture shader, leaving HDR10 in them.

use ash::vk;

use super::burn::{Buffer, buffer};
use super::{Made, Pipeline, Plane, barrier, destroy_made, make_plane};
use crate::decode::DecodeError;
use crate::picture::dovi::PARAMS_BYTES;
use crate::picture::words;

type Stage = vk::PipelineStageFlags2;
type Access = vk::AccessFlags2;
type ImageLayout = vk::ImageLayout;

/// The composing stage's SPIR-V, then the converting stage's.
const SHADERS: [&[u8]; 2] = [
    include_bytes!("../../../shaders/dovi5-0.spv"),
    include_bytes!("../../../shaders/dovi5-1.spv"),
];

/// Chroma samples a workgroup takes across and down.
const GROUP: u32 = 8;

/// The pass for one [`Pipeline`]'s pictures.
pub(crate) struct Dovi {
    made: Vec<Made>,
    layout: vk::PipelineLayout,
    stages: [vk::Pipeline; 2],
    /// One descriptor set and parameter buffer for each picture that may be in flight.
    sets: Vec<vk::DescriptorSet>,
    params: Vec<Buffer>,
    inputs: [Plane; 2],
    composed: [Plane; 2],
    groups: [u32; 2],
}

impl Dovi {
    /// The pass for `pipeline`'s pictures, which must come in at 10 bits, with `slots`
    /// parameter buffers.
    pub(crate) fn new(
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        pipeline: &Pipeline,
        slots: usize,
    ) -> Result<Self, DecodeError> {
        let input = pipeline.plan().input;
        if input.bit_depth != 10 {
            return Err(DecodeError::Unsupported(
                "Dolby Vision profile 5 in other than 10 bits".to_owned(),
            ));
        }
        let mut dovi = Self {
            made: Vec::new(),
            layout: vk::PipelineLayout::null(),
            stages: [vk::Pipeline::null(); 2],
            sets: Vec::new(),
            params: Vec::new(),
            inputs: pipeline.input_planes(),
            composed: [Plane::default(); 2],
            groups: input.chroma_size().map(|s| s.div_ceil(GROUP)),
        };
        match dovi.create(device, memory, input.size, slots) {
            Ok(()) => Ok(dovi),
            Err(e) => {
                // SAFETY: made from `device` just now, none of it in use.
                unsafe { dovi.destroy(device) };
                Err(e)
            }
        }
    }

    fn create(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        size: [u32; 2],
        slots: usize,
    ) -> Result<(), DecodeError> {
        let usage = vk::ImageUsageFlags::STORAGE;
        let chroma = size.map(|s| s.div_ceil(2));
        self.composed = [
            make_plane(
                &mut self.made,
                device,
                memory,
                vk::Format::R16_UINT,
                size,
                usage,
            )?,
            make_plane(
                &mut self.made,
                device,
                memory,
                vk::Format::R16G16_UINT,
                chroma,
                usage,
            )?,
        ];
        let set_layout = self.create_layouts(device)?;
        for (stage, spirv) in self.stages.iter_mut().zip(SHADERS) {
            *stage = create_pipeline(device, &mut self.made, self.layout, spirv)?;
        }
        for _ in 0..slots {
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
            let b = buffer(device, memory, PARAMS_BYTES as u64, usage, true)?;
            self.made.push(Made::Memory(b.memory));
            self.made.push(Made::Buffer(b.buffer));
            self.params.push(b);
        }
        self.create_sets(device, set_layout, slots)
    }

    fn create_layouts(
        &mut self,
        device: &ash::Device,
    ) -> Result<vk::DescriptorSetLayout, DecodeError> {
        let bindings: Vec<vk::DescriptorSetLayoutBinding<'_>> = (0..5)
            .map(|binding| {
                let kind = if binding < 4 {
                    vk::DescriptorType::STORAGE_IMAGE
                } else {
                    vk::DescriptorType::STORAGE_BUFFER
                };
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(kind)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            })
            .collect();
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: five distinct bindings of one descriptor each, for the compute stage. No
        // allocator.
        let set_layout = unsafe { device.create_descriptor_set_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateDescriptorSetLayout", e.as_raw()))?;
        self.made.push(Made::SetLayout(set_layout));
        let layouts = [set_layout];
        let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts);
        // SAFETY: one set layout of this device, no push constants.
        let layout = unsafe { device.create_pipeline_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreatePipelineLayout", e.as_raw()))?;
        self.made.push(Made::Layout(layout));
        self.layout = layout;
        Ok(set_layout)
    }

    fn create_sets(
        &mut self,
        device: &ash::Device,
        set_layout: vk::DescriptorSetLayout,
        slots: usize,
    ) -> Result<(), DecodeError> {
        let count = u32::try_from(slots).map_err(|_| DecodeError::Internal("too many slots"))?;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_IMAGE,
                descriptor_count: 4 * count,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: count,
            },
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(count)
            .pool_sizes(&sizes);
        // SAFETY: `slots` sets of four storage images and a storage buffer; no allocator.
        let pool = unsafe { device.create_descriptor_pool(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateDescriptorPool", e.as_raw()))?;
        self.made.push(Made::Pool(pool));
        let layouts = vec![set_layout; slots];
        let info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&layouts);
        // SAFETY: a pool with room for every set, a layout of this device.
        self.sets = unsafe { device.allocate_descriptor_sets(&info) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateDescriptorSets", e.as_raw()))?;
        let planes = [
            self.inputs[0],
            self.inputs[1],
            self.composed[0],
            self.composed[1],
        ];
        let images: Vec<[vk::DescriptorImageInfo; 1]> = planes
            .iter()
            .map(|p| {
                [vk::DescriptorImageInfo::default()
                    .image_view(p.view)
                    .image_layout(ImageLayout::GENERAL)]
            })
            .collect();
        for (set, params) in self.sets.iter().zip(&self.params) {
            let mut writes: Vec<vk::WriteDescriptorSet<'_>> = (0u32..)
                .zip(&images)
                .map(|(binding, info)| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(*set)
                        .dst_binding(binding)
                        .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                        .image_info(info)
                })
                .collect();
            let whole = [vk::DescriptorBufferInfo::default()
                .buffer(params.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)];
            writes.push(
                vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(&whole),
            );
            // SAFETY: each write names a binding of the set's layout, of its type: a view of an
            // image made with STORAGE usage (the input planes with the feature on, the composed
            // planes always), used in the GENERAL layout, or the whole of a storage buffer.
            unsafe { device.update_descriptor_sets(&writes, &[]) };
        }
        Ok(())
    }

    /// Puts one picture's [`crate::picture::dovi::params`] in parameter buffer `slot`.
    ///
    /// # Safety
    ///
    /// No submission may be reading that buffer.
    pub(crate) unsafe fn stage(&mut self, slot: usize, params: &[u8]) -> Result<(), DecodeError> {
        let target = self
            .params
            .get(slot)
            .ok_or(DecodeError::Internal("a parameter slot past the pass's"))?;
        if params.len() != PARAMS_BYTES {
            return Err(DecodeError::Internal("parameters of the wrong size"));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped whole for its
        // PARAMS_BYTES bytes while the pass lives, and no submission reads it (the caller's
        // promise), so nothing else touches these bytes.
        let out = unsafe { std::slice::from_raw_parts_mut(target.pointer, PARAMS_BYTES) };
        out.copy_from_slice(params);
        Ok(())
    }

    /// Records the pass on the input planes, just copied into (in TRANSFER_DST_OPTIMAL), with
    /// parameter buffer `slot`, leaving them in TRANSFER_DST_OPTIMAL with their writes made
    /// available, as the picture shader's first barrier expects of a copy.
    pub(crate) fn record(&self, device: &ash::Device, commands: vk::CommandBuffer, slot: usize) {
        let Some(&set) = self.sets.get(slot) else {
            return;
        };
        let rw = Access::SHADER_STORAGE_READ | Access::SHADER_STORAGE_WRITE;
        let compute = Stage::COMPUTE_SHADER;
        let mut before: Vec<_> = self
            .inputs
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (ImageLayout::TRANSFER_DST_OPTIMAL, ImageLayout::GENERAL),
                    (Stage::COPY, Access::TRANSFER_WRITE),
                    (compute, rw),
                )
            })
            .collect();
        before.extend(self.composed.iter().map(|p| {
            barrier(
                p.image,
                (ImageLayout::UNDEFINED, ImageLayout::GENERAL),
                (compute, Access::SHADER_STORAGE_READ),
                (compute, Access::SHADER_STORAGE_WRITE),
            )
        }));
        let mut between: Vec<_> = self
            .composed
            .iter()
            .map(|p| {
                let general = (ImageLayout::GENERAL, ImageLayout::GENERAL);
                barrier(
                    p.image,
                    general,
                    (compute, Access::SHADER_STORAGE_WRITE),
                    (compute, Access::SHADER_STORAGE_READ),
                )
            })
            .collect();
        between.extend(self.inputs.iter().map(|p| {
            let general = (ImageLayout::GENERAL, ImageLayout::GENERAL);
            barrier(
                p.image,
                general,
                (compute, Access::SHADER_STORAGE_READ),
                (compute, Access::SHADER_STORAGE_WRITE),
            )
        }));
        let after: Vec<_> = self
            .inputs
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (ImageLayout::GENERAL, ImageLayout::TRANSFER_DST_OPTIMAL),
                    (compute, Access::SHADER_STORAGE_WRITE),
                    (Stage::COPY, Access::TRANSFER_WRITE),
                )
            })
            .collect();
        let [x, y] = self.groups;
        // SAFETY: recording on a compute queue. The input planes were copied into in this
        // command buffer, so they are in TRANSFER_DST_OPTIMAL; the composed planes' last
        // contents are unneeded, so they start from UNDEFINED, after the last picture's reads.
        // The first stage reads the inputs and writes the composed planes; the barrier between
        // makes those writes visible to the second, which reads them and writes the inputs.
        // The last barrier puts the inputs back where a copy leaves them, its writes made
        // available, so the picture shader's barrier from TRANSFER_DST_OPTIMAL takes them. The
        // set is this pass's, naming its planes in GENERAL and parameter buffer `slot`, written
        // by the host before submission. The workgroup counts are at most 1,024 each way
        // (`picture::MAX_SIDE`, halved, over 8).
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&before),
            );
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[set],
                &[],
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.stages[0]);
            device.cmd_dispatch(commands, x, y, 1);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&between),
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.stages[1]);
            device.cmd_dispatch(commands, x, y, 1);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&after),
            );
        }
    }

    /// Destroys everything the pass made.
    ///
    /// # Safety
    ///
    /// Made from `device`, and nothing submitted uses it any more.
    pub(crate) unsafe fn destroy(&mut self, device: &ash::Device) {
        self.params.clear();
        // SAFETY: as the caller promises; the parameter buffers are among `made`.
        unsafe { destroy_made(device, &mut self.made) };
    }
}

/// One of `dovi5.comp`'s stages as a compute pipeline with `layout`.
fn create_pipeline(
    device: &ash::Device,
    made: &mut Vec<Made>,
    layout: vk::PipelineLayout,
    spirv: &[u8],
) -> Result<vk::Pipeline, DecodeError> {
    let code = words(spirv).ok_or(DecodeError::Internal("a shader not SPIR-V"))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&code);
    // SAFETY: SPIR-V that spirv-val passed for Vulkan 1.3 (shaders/build.sh); no allocator.
    let module = unsafe { device.create_shader_module(&info, None) }
        .map_err(|e| DecodeError::Vulkan("vkCreateShaderModule", e.as_raw()))?;
    made.push(Made::Shader(module));
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module)
        .name(c"main");
    let info = [vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(layout)];
    // SAFETY: a compute stage of a module of this device whose resources the layout declares
    // (four storage images and a storage buffer in set 0); no cache, no allocator.
    let pipelines =
        unsafe { device.create_compute_pipelines(vk::PipelineCache::null(), &info, None) }
            .map_err(|(_, e)| DecodeError::Vulkan("vkCreateComputePipelines", e.as_raw()))?;
    let pipeline = pipelines.first().copied().unwrap_or_default();
    made.push(Made::Pipeline(pipeline));
    Ok(pipeline)
}
