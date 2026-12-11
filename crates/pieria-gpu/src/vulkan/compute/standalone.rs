//! Pictures from the host through the picture shader: [`Processor`] opens its own logical
//! device with one compute queue, copies each picture into a mapped buffer, has the GPU copy it
//! in, run the shader and copy the result out, waits, and hands the result on. One picture is
//! on the GPU at a time.

use std::ffi::CStr;
use std::marker::PhantomData;
use std::ptr;
use std::time::Duration;

use ash::vk;
use pieria_core::Limits;

use super::burn::Overlay;
use super::{Pipeline, padded_bytes, unsuitable};
use crate::decode::{DecodeError, Frame};
use crate::names;
use crate::picture::burn::Bitmap;
use crate::picture::burn::Coding;
use crate::picture::{Layout, Settings, Tiling};
use crate::vulkan::encoder::memory::memory_type;
use crate::vulkan::{MAX_QUEUE_FAMILIES, Vulkan, two_calls};

/// How long Pieria waits for the GPU to finish one picture before deciding it has stopped.
const TIMEOUT: Duration = Duration::from_secs(20);

/// A host-visible buffer, mapped while it lives.
#[derive(Clone, Copy)]
struct Mapped {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    pointer: *mut u8,
    size: u64,
}

/// The picture shader on a device of its own.
pub(crate) struct Processor<'v> {
    device: ash::Device,
    queue: vk::Queue,
    pool: vk::CommandPool,
    commands: vk::CommandBuffer,
    fence: vk::Fence,
    /// The timestamp pool, nanoseconds per tick, and the mask of valid bits, where the queue
    /// writes timestamps.
    timestamps: Option<(vk::QueryPool, f64, u64)>,
    upload: Mapped,
    download: Mapped,
    pipeline: Pipeline,
    /// The composite after the shader, where bitmaps are burned in.
    overlay: Option<Overlay>,
    memory: vk::PhysicalDeviceMemoryProperties,
    /// The device's `maxStorageBufferRange`.
    max_range: u64,
    limits: Limits,
    name: String,
    shader_time: Duration,
    pictures: u64,
    broken: bool,
    _instance: PhantomData<&'v Vulkan>,
}

/// The first family of `families` (flags, count, valid timestamp bits) with a compute queue.
fn compute_family(families: &[(vk::QueueFlags, u32, u32)]) -> Option<(u32, u32)> {
    (0u32..)
        .zip(families)
        .find(|(_, (flags, count, _))| flags.contains(vk::QueueFlags::COMPUTE) && *count > 0)
        .map(|(index, &(_, _, bits))| (index, bits))
}

/// Opens a processor for `settings` on the device numbered `device`, or on the first that
/// runs the shader.
pub(crate) fn open<'v>(
    vulkan: &'v Vulkan,
    device: Option<usize>,
    settings: &Settings,
    limits: &Limits,
) -> Result<Processor<'v>, DecodeError> {
    open_planned(vulkan, device, settings.plan(limits)?, limits, None)
}

/// As [`open`], with bands whose intermediate takes at most `band_bytes` and workgroups of
/// `tiling`'s shape, whatever the device: the tests check band seams and both shapes this way.
#[cfg(test)]
pub(crate) fn open_with<'v>(
    vulkan: &'v Vulkan,
    device: Option<usize>,
    settings: &Settings,
    limits: &Limits,
    (band_bytes, tiling): (u64, Tiling),
) -> Result<Processor<'v>, DecodeError> {
    let plan = settings.plan_in_bands(limits, band_bytes)?;
    open_planned(vulkan, device, plan, limits, Some(tiling))
}

/// As [`open`], for `plan`, in workgroups of `tiling`'s shape or else the one chosen for the
/// device's vendor.
fn open_planned<'v>(
    vulkan: &'v Vulkan,
    device: Option<usize>,
    plan: crate::picture::Plan,
    limits: &Limits,
    tiling: Option<Tiling>,
) -> Result<Processor<'v>, DecodeError> {
    let indices: Vec<usize> = match device {
        Some(index) => vec![index],
        None => (0..vulkan.devices.len()).collect(),
    };
    let mut why = "Vulkan lists no device".to_owned();
    for index in indices {
        let Some(physical) = vulkan.device(index) else {
            return Err(DecodeError::Unsupported(
                "there's no device of that number".to_owned(),
            ));
        };
        if let Some(reason) = unsuitable(vulkan, physical) {
            why = reason.to_owned();
            continue;
        }
        let get = vulkan
            .instance
            .fp_v1_0()
            .get_physical_device_queue_family_properties;
        let blank = vk::QueueFamilyProperties::default();
        let listed = two_calls(&vulkan.limits, MAX_QUEUE_FAMILIES, blank, |count, out| {
            // SAFETY: a physical device of this instance; `count` points to a u32 and `out`
            // is null or points to `*count` structures.
            unsafe { get(physical.handle, count, out) };
            vk::Result::SUCCESS
        })
        .map_err(|e| match e {
            crate::Failure::Limit(e) => DecodeError::Limit(e),
            crate::Failure::Vulkan(code) => {
                DecodeError::Vulkan("vkGetPhysicalDeviceQueueFamilyProperties", code)
            }
        })?;
        let families: Vec<_> = listed
            .items
            .iter()
            .map(|f| (f.queue_flags, f.queue_count, f.timestamp_valid_bits))
            .collect();
        let Some(family) = compute_family(&families) else {
            why = "the device has no compute queue".to_owned();
            continue;
        };
        let tiling = tiling.unwrap_or(Tiling::for_vendor(physical.properties.vendor_id));
        return Processor::new(vulkan, physical, family, (plan, tiling), *limits);
    }
    Err(DecodeError::Unsupported(why))
}

impl<'v> Processor<'v> {
    fn new(
        vulkan: &'v Vulkan,
        physical: &crate::vulkan::PhysicalDevice,
        (family, timestamp_bits): (u32, u32),
        (plan, tiling): (crate::picture::Plan, Tiling),
        limits: Limits,
    ) -> Result<Self, DecodeError> {
        let device = create_device(vulkan, physical.handle, family)?;
        // SAFETY: a physical device of this instance; the call has no other rule.
        let memory = unsafe {
            vulkan
                .instance
                .get_physical_device_memory_properties(physical.handle)
        };
        let (input, output) = (plan.input, plan.output);
        let pipeline = match Pipeline::new(&device, &memory, plan, tiling) {
            Ok(pipeline) => pipeline,
            Err(e) => {
                // SAFETY: nothing else was created from the device.
                unsafe { device.destroy_device(None) };
                return Err(e);
            }
        };
        // SAFETY: the device was created with one queue of this family.
        let queue = unsafe { device.get_device_queue(family, 0) };
        let period = f64::from(physical.properties.limits.timestamp_period);
        let mut processor = Self {
            device,
            queue,
            pool: vk::CommandPool::null(),
            commands: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            timestamps: None,
            upload: blank(),
            download: blank(),
            pipeline,
            overlay: None,
            memory,
            max_range: u64::from(physical.properties.limits.max_storage_buffer_range),
            limits,
            name: names::text(&physical.properties.device_name),
            shader_time: Duration::ZERO,
            pictures: 0,
            broken: false,
            _instance: PhantomData,
        };
        // From here `processor`'s Drop frees whatever was made on any return.
        processor.create_commands(family)?;
        if timestamp_bits > 0 && period > 0.0 {
            processor.create_timestamps(period, timestamp_bits)?;
        }
        processor.upload = processor.mapped(&memory, &input, vk::BufferUsageFlags::TRANSFER_SRC)?;
        processor.download =
            processor.mapped(&memory, &output, vk::BufferUsageFlags::TRANSFER_DST)?;
        Ok(processor)
    }

    /// The device's name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The GPU time spent in the shader so far, where the queue writes timestamps.
    pub(crate) fn shader_time(&self) -> Option<Duration> {
        self.timestamps.map(|_| self.shader_time)
    }

    fn create_commands(&mut self, family: u32) -> Result<(), DecodeError> {
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(family);
        // SAFETY: a family the device was created with; no allocator.
        self.pool = unsafe { self.device.create_command_pool(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateCommandPool", e.as_raw()))?;
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(self.pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: a pool of this device; the buffer is freed with it.
        let buffers = unsafe { self.device.allocate_command_buffers(&info) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateCommandBuffers", e.as_raw()))?;
        self.commands = buffers.first().copied().unwrap_or_default();
        // SAFETY: a plain fence, unsignalled; no allocator.
        self.fence = unsafe {
            self.device
                .create_fence(&vk::FenceCreateInfo::default(), None)
        }
        .map_err(|e| DecodeError::Vulkan("vkCreateFence", e.as_raw()))?;
        Ok(())
    }

    fn create_timestamps(&mut self, period: f64, bits: u32) -> Result<(), DecodeError> {
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(2);
        // SAFETY: a pool of two timestamp queries; no allocator.
        let pool = unsafe { self.device.create_query_pool(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateQueryPool", e.as_raw()))?;
        let mask = if bits >= 64 {
            u64::MAX
        } else {
            (1 << bits) - 1
        };
        self.timestamps = Some((pool, period, mask));
        Ok(())
    }

    /// A buffer holding a picture of `layout` (with its chroma plane's padding) in
    /// host-visible, coherent memory, mapped.
    fn mapped(
        &self,
        memory: &vk::PhysicalDeviceMemoryProperties,
        layout: &Layout,
        usage: vk::BufferUsageFlags,
    ) -> Result<Mapped, DecodeError> {
        let size = padded_bytes(layout);
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: a size that isn't zero (a picture is at least 1x1); no allocator.
        let buffer = unsafe { self.device.create_buffer(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateBuffer", e.as_raw()))?;
        let mut mapped = Mapped { buffer, ..blank() };
        let bound = self.bind_mapped(memory, &mut mapped, size);
        if bound.is_err() {
            // SAFETY: made from this device just now, not in use; its memory, if any, too.
            unsafe { self.free(&mapped) };
        }
        bound.map(|()| mapped)
    }

    fn bind_mapped(
        &self,
        memory: &vk::PhysicalDeviceMemoryProperties,
        mapped: &mut Mapped,
        size: u64,
    ) -> Result<(), DecodeError> {
        // SAFETY: a buffer of this device.
        let requirements = unsafe { self.device.get_buffer_memory_requirements(mapped.buffer) };
        if requirements.size < size || requirements.size > super::MAX_DEVICE_ALLOCATION {
            return Err(DecodeError::Unsupported(format!(
                "the driver asks for {} bytes for a {size}-byte buffer",
                requirements.size
            )));
        }
        let count = usize::try_from(memory.memory_type_count).unwrap_or(0);
        let types = memory.memory_types.get(..count).unwrap_or(&[]);
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let index = memory_type(
            types,
            requirements.memory_type_bits,
            host,
            vk::MemoryPropertyFlags::HOST_CACHED,
        )
        .ok_or_else(|| DecodeError::Unsupported("no host-visible memory suits".to_owned()))?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        // SAFETY: a size that isn't zero, of a type the device lists and the buffer allows.
        mapped.memory = unsafe { self.device.allocate_memory(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateMemory", e.as_raw()))?;
        // SAFETY: memory allocated for this buffer's requirements, bound at offset 0.
        unsafe {
            self.device
                .bind_buffer_memory(mapped.buffer, mapped.memory, 0)
        }
        .map_err(|e| DecodeError::Vulkan("vkBindBufferMemory", e.as_raw()))?;
        // SAFETY: host-visible memory, not mapped before, mapped whole.
        let pointer = unsafe {
            self.device.map_memory(
                mapped.memory,
                0,
                vk::WHOLE_SIZE,
                vk::MemoryMapFlags::empty(),
            )
        }
        .map_err(|e| DecodeError::Vulkan("vkMapMemory", e.as_raw()))?;
        mapped.pointer = pointer.cast::<u8>();
        mapped.size = size;
        Ok(())
    }

    /// Destroys a buffer and frees its memory.
    ///
    /// # Safety
    ///
    /// Both are this device's (or null), not in use, and not used again.
    unsafe fn free(&self, mapped: &Mapped) {
        // SAFETY: as the caller promises; null handles are ignored.
        unsafe {
            self.device.destroy_buffer(mapped.buffer, None);
            self.device.free_memory(mapped.memory, None);
        }
    }

    /// Burns bitmaps into each picture after the shader, their colours turned into Y'CbCr as
    /// `coding` says, or not with `None`.
    /// Refused after a failure: a submission that timed out may still be running and using
    /// the composite's objects.
    pub(crate) fn set_burn_in(&mut self, coding: Option<Coding>) -> Result<(), DecodeError> {
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the processor failed earlier".to_owned(),
            ));
        }
        if let Some(mut old) = self.overlay.take() {
            // SAFETY: this device's. The processor hasn't failed, so every submission was
            // waited for until its fence signalled (a timeout breaks it, refused above): none
            // is pending.
            unsafe { old.destroy(&self.device) };
        }
        if let Some(coding) = coding {
            let overlay = Overlay::new(
                &self.device,
                &self.pipeline,
                coding,
                (1, self.max_range),
                &self.limits,
            )?;
            self.overlay = Some(overlay);
        }
        Ok(())
    }

    /// Runs the shader on `data`, a picture of the settings' input layout, and hands the
    /// result to `sink` with `order`. A picture of another size is refused, and the processor
    /// goes on; after any other failure but handing the result on, it refuses further work.
    pub(crate) fn process(
        &mut self,
        data: &[u8],
        order: i32,
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.process_with(data, order, &[], sink)
    }

    /// As [`Processor::process`], burning `bitmaps` in where [`Processor::set_burn_in`] asked
    /// for it.
    pub(crate) fn process_with(
        &mut self,
        data: &[u8],
        order: i32,
        bitmaps: &[Bitmap],
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the processor failed earlier".to_owned(),
            ));
        }
        let input = self.pipeline.plan().input;
        if data.len() as u64 != input.frame_bytes() {
            let [width, height] = input.size;
            return Err(DecodeError::Unsupported(format!(
                "a picture of {} bytes, where {width}x{height} at {} bits takes {}",
                data.len(),
                input.bit_depth,
                input.frame_bytes()
            )));
        }
        let result = self.run(data, order, bitmaps, sink);
        if result.is_err() && !matches!(result, Err(DecodeError::Write(_))) {
            self.broken = true;
        }
        result
    }

    fn run(
        &mut self,
        data: &[u8],
        order: i32,
        bitmaps: &[Bitmap],
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        let input = self.pipeline.plan().input;
        let output = self.pipeline.plan().output;
        self.fill_upload(&input, data)?;
        let staged = self.stage(bitmaps)?;
        self.submit(staged.as_ref())?;
        self.read_timestamps()?;
        self.pictures += 1;
        let bytes = self.take_download(&output)?;
        let frame = Frame {
            size: output.size,
            data: bytes,
            order,
        };
        sink(&frame).map_err(|e| DecodeError::Write(e.kind()))
    }
}

/// A null buffer, for a processor's fields before they are made.
fn blank() -> Mapped {
    Mapped {
        buffer: vk::Buffer::null(),
        memory: vk::DeviceMemory::null(),
        pointer: ptr::null_mut(),
        size: 0,
    }
}

/// Creates a logical device with one queue of `family`, synchronization2 and extended storage
/// image formats on.
fn create_device(
    vulkan: &Vulkan,
    physical: vk::PhysicalDevice,
    family: u32,
) -> Result<ash::Device, DecodeError> {
    let priority = [1.0f32];
    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&priority)];
    let features =
        vk::PhysicalDeviceFeatures::default().shader_storage_image_extended_formats(true);
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_features(&features)
        .push_next(&mut vulkan_13);
    // SAFETY: a Vulkan 1.3 physical device of this instance that offers both features
    // (`unsuitable` checked them), so the 1.3 features structure may be chained; one queue of a
    // family it lists with at least one. No extensions, no allocator.
    let device = unsafe { vulkan.instance.create_device(physical, &info, None) }
        .map_err(|e| DecodeError::Vulkan("vkCreateDevice", e.as_raw()))?;
    const FUNCTIONS: [&CStr; 3] = [
        c"vkQueueSubmit2",
        c"vkCmdPipelineBarrier2",
        c"vkCmdWriteTimestamp2",
    ];
    for name in FUNCTIONS {
        // SAFETY: a device of this instance and a NUL-terminated name.
        let found = unsafe {
            (vulkan.instance.fp_v1_0().get_device_proc_addr)(device.handle(), name.as_ptr())
        };
        if found.is_none() {
            // SAFETY: nothing was created from the device.
            unsafe { device.destroy_device(None) };
            return Err(DecodeError::Unsupported(format!(
                "the driver lacks {}",
                name.to_string_lossy()
            )));
        }
    }
    Ok(device)
}

mod run;

#[cfg(test)]
mod tests;
