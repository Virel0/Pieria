//! Dolby Vision profile 5's pass on a device (the `dolby-vision-5` feature): [`Dovi`] holds
//! `dovi5.comp`'s two pipelines, the composed planes between them, the pass's output planes, and
//! a parameter buffer and descriptor set for each picture that may be in flight. It runs on a
//! [`Pipeline`]'s input planes after a picture is copied in, reading them through a sampler, and
//! copies its HDR10 output back over them before the picture shader, so the pipeline's planes
//! keep their usage and the picture shader finds them as a copy leaves them. Conversions that
//! need the shader's double-float arithmetic are queued by the second stage and done by a third,
//! so they don't hold up the rest (`dovi5.comp` says why).

use ash::vk;

use super::burn::{Buffer, buffer};
use super::{Made, Pipeline, Plane, destroy_made, make_plane};
use crate::decode::DecodeError;
use crate::picture::dovi::PARAMS_BYTES;
use crate::picture::words;

mod record;

/// The composing stage's SPIR-V, the converting stage's, then the steep conversions'.
const SHADERS: [&[u8]; 3] = [
    include_bytes!("../../../shaders/dovi5-0.spv"),
    include_bytes!("../../../shaders/dovi5-1.spv"),
    include_bytes!("../../../shaders/dovi5-2.spv"),
];

/// Queued steep conversions each of the third stage's indirect dispatches takes, and the most
/// dispatches: `dovi5.comp`'s `CHUNK` and `CHUNKS`.
const CHUNK: u64 = 16_384;
const CHUNKS: u64 = 64;

/// Bytes of the queue's header: its count, then each chunk's dispatch (four words each).
const QUEUE_HEADER: u64 = 16 + 16 * CHUNKS;

/// Bytes of one queued conversion: its I, P and T, and the sample it goes to.
const QUEUED: u64 = 16;

/// The conversions the queue holds for pictures of `size`: one in sixteen of the picture's
/// conversions (each luma sample's and each chroma sample's), rounded up to whole chunks, at
/// most every chunk's. A queue that fills leaves the rest to be converted in place, so this
/// bounds the memory, not what is converted.
fn queue_room(size: [u32; 2]) -> u64 {
    let luma = u64::from(size[0]) * u64::from(size[1]);
    let chroma = u64::from(size[0].div_ceil(2)) * u64::from(size[1].div_ceil(2));
    let room = (luma + chroma).div_ceil(16).next_multiple_of(CHUNK);
    #[cfg(test)]
    let room = hooks::ROOM.get().unwrap_or(room);
    room.min(CHUNK * CHUNKS)
}

/// The queue's header as the host sets it before each picture: nothing queued, and each
/// chunk's dispatch of no workgroups across, one down and one deep.
fn queue_header() -> Vec<u8> {
    let mut header = vec![0u8; 16];
    for _ in 0..CHUNKS {
        for word in [0u32, 1, 1, 0] {
            header.extend(word.to_ne_bytes());
        }
    }
    header
}

/// Chroma samples a workgroup takes across and down.
const GROUP: u32 = 8;

/// Chroma rows each dispatch takes, so that one never runs long: at 4K, 61,440 conversions,
/// each in 32-bit floats but where the exact path is needed.
const BAND_ROWS: u32 = 32;

/// The pass for one [`Pipeline`]'s pictures.
pub(crate) struct Dovi {
    made: Vec<Made>,
    layout: vk::PipelineLayout,
    stages: [vk::Pipeline; 3],
    /// One descriptor set and parameter buffer for each picture that may be in flight.
    sets: Vec<vk::DescriptorSet>,
    params: Vec<Buffer>,
    inputs: [Plane; 2],
    composed: [Plane; 2],
    output: [Plane; 2],
    /// The queue of steep conversions, and the third stage's dispatches it has room for.
    queue: Buffer,
    chunks: u32,
    /// Workgroups across, and the chroma rows.
    groups: u32,
    rows: u32,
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
            stages: [vk::Pipeline::null(); 3],
            sets: Vec::new(),
            params: Vec::new(),
            inputs: pipeline.input_planes(),
            composed: [Plane::default(); 2],
            output: [Plane::default(); 2],
            queue: Buffer::NONE,
            chunks: 0,
            groups: input.chroma_size()[0].div_ceil(GROUP),
            rows: input.chroma_size()[1],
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
        let chroma = size.map(|s| s.div_ceil(2));
        let formats = [vk::Format::R16_UINT, vk::Format::R16G16_UINT];
        let storage = vk::ImageUsageFlags::STORAGE;
        let copied = storage | vk::ImageUsageFlags::TRANSFER_SRC;
        for (i, (format, extent)) in formats.into_iter().zip([size, chroma]).enumerate() {
            let made = &mut self.made;
            let composed = make_plane(made, device, memory, format, extent, storage)?;
            let output = make_plane(made, device, memory, format, extent, copied)?;
            if let (Some(c), Some(o)) = (self.composed.get_mut(i), self.output.get_mut(i)) {
                *c = composed;
                *o = output;
            }
        }
        let room = queue_room(size);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::INDIRECT_BUFFER
            | vk::BufferUsageFlags::TRANSFER_DST;
        // Tests read how many conversions were queued, so there the queue is host-visible.
        let queue = buffer(
            device,
            memory,
            QUEUE_HEADER + QUEUED * room,
            usage,
            cfg!(test),
        )?;
        self.made.push(Made::Memory(queue.memory));
        self.made.push(Made::Buffer(queue.buffer));
        self.queue = queue;
        self.chunks = u32::try_from(room.div_ceil(CHUNK)).unwrap_or(0);
        let sampler = self.create_sampler(device)?;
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
        self.create_sets(device, set_layout, sampler, slots)
    }

    fn create_sampler(&mut self, device: &ash::Device) -> Result<vk::Sampler, DecodeError> {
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
        // normalised coordinates (the shader reads with texelFetch). No allocator.
        let sampler = unsafe { device.create_sampler(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateSampler", e.as_raw()))?;
        self.made.push(Made::Sampler(sampler));
        Ok(sampler)
    }

    /// The type of binding `binding`: the input planes sampled, the composed and output planes
    /// as storage images, the parameters and the queue storage buffers.
    fn kind(binding: u32) -> vk::DescriptorType {
        match binding {
            0 | 1 => vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            4 | 7 => vk::DescriptorType::STORAGE_BUFFER,
            _ => vk::DescriptorType::STORAGE_IMAGE,
        }
    }

    fn create_layouts(
        &mut self,
        device: &ash::Device,
    ) -> Result<vk::DescriptorSetLayout, DecodeError> {
        let bindings: Vec<vk::DescriptorSetLayoutBinding<'_>> = (0..8)
            .map(|binding| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(Self::kind(binding))
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            })
            .collect();
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: eight distinct bindings of one descriptor each, for the compute stage. No
        // allocator.
        let set_layout = unsafe { device.create_descriptor_set_layout(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateDescriptorSetLayout", e.as_raw()))?;
        self.made.push(Made::SetLayout(set_layout));
        let layouts = [set_layout];
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .offset(0)
            .size(4)];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: one set layout of this device; one push constant range for the compute stage
        // of 4 bytes, a non-zero multiple of 4 within the 128 every device offers.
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
        sampler: vk::Sampler,
        slots: usize,
    ) -> Result<(), DecodeError> {
        let count = u32::try_from(slots).map_err(|_| DecodeError::Internal("too many slots"))?;
        let size = |ty, n: u32| vk::DescriptorPoolSize {
            ty,
            descriptor_count: n * count,
        };
        let sizes = [
            size(vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 2),
            size(vk::DescriptorType::STORAGE_IMAGE, 4),
            size(vk::DescriptorType::STORAGE_BUFFER, 2),
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(count)
            .pool_sizes(&sizes);
        // SAFETY: `slots` sets of two sampled images, four storage images and two storage
        // buffers; no allocator.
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
        let [i0, i1] = self.inputs;
        let [c0, c1] = self.composed;
        let [o0, o1] = self.output;
        let images: Vec<(u32, [vk::DescriptorImageInfo; 1])> =
            [(0, i0), (1, i1), (2, c0), (3, c1), (5, o0), (6, o1)]
                .into_iter()
                .map(|(binding, p)| {
                    let info = vk::DescriptorImageInfo::default()
                        .sampler(if binding < 2 {
                            sampler
                        } else {
                            vk::Sampler::null()
                        })
                        .image_view(p.view)
                        .image_layout(vk::ImageLayout::GENERAL);
                    (binding, [info])
                })
                .collect();
        for (set, params) in self.sets.iter().zip(&self.params) {
            let mut writes: Vec<vk::WriteDescriptorSet<'_>> = images
                .iter()
                .map(|(binding, info)| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(*set)
                        .dst_binding(*binding)
                        .descriptor_type(Self::kind(*binding))
                        .image_info(info)
                })
                .collect();
            let whole = |b: &Buffer| {
                [vk::DescriptorBufferInfo::default()
                    .buffer(b.buffer)
                    .offset(0)
                    .range(vk::WHOLE_SIZE)]
            };
            let buffers = [(4, whole(params)), (7, whole(&self.queue))];
            for (binding, info) in &buffers {
                writes.push(
                    vk::WriteDescriptorSet::default()
                        .dst_set(*set)
                        .dst_binding(*binding)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .buffer_info(info),
                );
            }
            // SAFETY: each write names a binding of the set's layout, of its type: the sampler
            // and a view of an input plane (made with SAMPLED usage), or a view of an image
            // made with STORAGE usage (the composed and output planes), each used in the GENERAL
            // layout; or the whole of a storage buffer (the parameters or the queue).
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

    /// How many steep conversions the last picture's second stage found (queued or, past the
    /// queue's room, converted in place).
    ///
    /// # Safety
    ///
    /// No submission with this pass recorded in it is pending: the last one has finished and
    /// was waited for (a fence or semaphore wait, which makes the writes its host barrier made
    /// available visible to the host). In tests the pass records that barrier after its third
    /// stage, from the shader's writes of the count to host reads.
    #[cfg(test)]
    pub(crate) unsafe fn steep(&self) -> u32 {
        if self.queue.pointer.is_null() {
            return 0;
        }
        // SAFETY: the queue's memory is host-visible and coherent in tests, mapped whole while
        // the pass lives; its first word is the count, aligned as mapped memory is. No
        // submission writes it now, and the last one's writes are visible to the host (the
        // caller's promise).
        unsafe { self.queue.pointer.cast::<u32>().read() }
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
    // (two sampled images, four storage images and two storage buffers in set 0); no cache, no
    // allocator.
    let pipelines =
        unsafe { device.create_compute_pipelines(vk::PipelineCache::null(), &info, None) }
            .map_err(|(_, e)| DecodeError::Vulkan("vkCreateComputePipelines", e.as_raw()))?;
    let pipeline = pipelines.first().copied().unwrap_or_default();
    made.push(Made::Pipeline(pipeline));
    Ok(pipeline)
}

/// What tests set on the GPU test thread, where every pass of a test is made.
#[cfg(test)]
pub(crate) mod hooks {
    use std::cell::Cell;

    thread_local! {
        /// The queue's room in conversions for passes made from now on, in place of
        /// `queue_room`'s (still at most every chunk's).
        pub(crate) static ROOM: Cell<Option<u64>> = const { Cell::new(None) };
    }
}
