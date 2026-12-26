//! Decoded pictures through the picture shader on their way out, so they never leave the GPU
//! between decoding and processing: each picture is copied from its slot into the pipeline's
//! input planes, the shader runs, and its output planes are copied into a readback buffer, on the
//! copy queue, which computes where a session processes pictures: all in one submission, or, where
//! that queue isn't the decode queue, in two, so later pictures decode while the shader runs
//! ([`super::overlap`]).

use std::time::Duration;

use ash::vk;
use pieria_core::Limits;

use super::{READBACKS, Session};
use crate::decode::{DecodeError, Format};
use crate::picture::burn::{Overlays, Target};
use crate::picture::{Layout, Process, Tiling};
use crate::vulkan::compute::burn::{Overlay, Staged};
use crate::vulkan::compute::record::{Source, Timestamps};
use crate::vulkan::compute::{Pipeline, padded_bytes};
use crate::vulkan::{MAX_QUEUE_FAMILIES, two_calls};

/// One picture's way through the pipeline, checked: where it comes from, the readback buffer it
/// goes to, its timestamps, and the layout put out.
#[derive(Clone, Copy)]
pub(super) struct Processed {
    pub(super) source: Source,
    pub(super) target: vk::Buffer,
    pub(super) timestamps: Option<Timestamps>,
    pub(super) output: Layout,
    /// The parameter buffer of Dolby Vision profile 5's pass for this picture, if it has one.
    #[cfg(feature = "dolby-vision-5")]
    pub(super) dovi: Option<usize>,
}

/// The bytes the largest picture `process` puts out takes in a readback buffer, for pictures
/// of up to `extent` at `bit_depth`.
fn largest_output(process: &Process, extent: [u32; 2], bit_depth: u8) -> u64 {
    padded_bytes(&process.settings(extent, bit_depth).output)
}

/// Whether readback buffers of `room` bytes hold what `process` puts out for pictures of up to
/// `extent` at `bit_depth`.
pub(super) fn fits(process: &Process, extent: [u32; 2], bit_depth: u8, room: u64) -> bool {
    largest_output(process, extent, bit_depth) <= room
}

/// What a session processes its pictures with.
pub(crate) struct Processing {
    pub(super) process: Process,
    /// The pipeline for the last pictures' size and depth, made when the first comes out.
    pub(super) pipeline: Option<Pipeline>,
    limits: Limits,
    /// Two timestamp queries for each readback buffer (whose picture is handed on before the
    /// buffer is used again), nanoseconds per tick and the mask of valid bits, where the copy
    /// family writes timestamps.
    timestamps: Option<(vk::QueryPool, f64, u64)>,
    shader_time: Duration,
    /// The composite for the pipeline's pictures where bitmaps are burned in, and the colour
    /// coding it was made for.
    pub(super) overlay: Option<(Overlay, Target)>,
    /// The pictures put out so far.
    pub(super) shown: u64,
    /// The device's `maxStorageBufferRange`, for the composite's buffers.
    pub(super) max_range: u64,
    /// The shape of the picture shader's workgroups on the device.
    tiling: Tiling,
    /// Dolby Vision profile 5's pass and the next picture's parameters.
    #[cfg(feature = "dolby-vision-5")]
    pub(super) dovi: super::dovi::DoviState,
}

impl Processing {
    pub(super) fn new(process: Process, limits: Limits, max_range: u64, tiling: Tiling) -> Self {
        Self {
            process,
            pipeline: None,
            limits,
            timestamps: None,
            shader_time: Duration::ZERO,
            overlay: None,
            shown: 0,
            max_range,
            tiling,
            #[cfg(feature = "dolby-vision-5")]
            dovi: super::dovi::DoviState::default(),
        }
    }

    /// The GPU time spent in the shader so far, where the copy queue writes timestamps.
    pub(super) fn shader_time(&self) -> Option<Duration> {
        self.timestamps.map(|_| self.shader_time)
    }

    /// The largest picture the shader puts out for pictures of up to `extent` at `bit_depth`,
    /// as a readback buffer must hold it.
    pub(super) fn largest_output(&self, extent: [u32; 2], bit_depth: u8) -> u64 {
        largest_output(&self.process, extent, bit_depth)
    }

    /// Destroys the pipeline and the query pool.
    ///
    /// # Safety
    ///
    /// `device` is the session's, and nothing submitted is pending.
    pub(super) unsafe fn destroy(&mut self, device: &ash::Device) {
        // SAFETY: as the caller promises.
        #[cfg(feature = "dolby-vision-5")]
        unsafe {
            self.dovi.destroy(device);
        }
        if let Some((mut overlay, _)) = self.overlay.take() {
            // SAFETY: as the caller promises.
            unsafe { overlay.destroy(device) };
        }
        if let Some(mut pipeline) = self.pipeline.take() {
            // SAFETY: as the caller promises.
            unsafe { pipeline.destroy(device) };
        }
        if let Some((pool, _, _)) = self.timestamps.take() {
            // SAFETY: a pool of this device, not in use (as the caller promises).
            unsafe { device.destroy_query_pool(pool, None) };
        }
    }
}

impl Session {
    /// Makes the timestamp queries, where the copy family writes timestamps: `bits` valid
    /// bits, `period` nanoseconds a tick.
    pub(super) fn create_timestamps(&mut self, bits: u32, period: f32) -> Result<(), DecodeError> {
        let Some(processing) = self.processing.as_mut() else {
            return Ok(());
        };
        if bits == 0 || period <= 0.0 {
            return Ok(());
        }
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(2 * READBACKS as u32);
        // SAFETY: a pool of timestamp queries; no allocator.
        let pool = unsafe { self.device.create_query_pool(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateQueryPool", e.as_raw()))?;
        let mask = if bits >= 64 {
            u64::MAX
        } else {
            (1 << bits) - 1
        };
        processing.timestamps = Some((pool, f64::from(period), mask));
        Ok(())
    }

    /// Has the next picture put out processed as its own sequence asks, `process`.
    pub(super) fn process_as(&mut self, process: Option<Process>) {
        if let (Some(processing), Some(process)) = (self.processing.as_mut(), process) {
            processing.process = process;
        }
    }

    /// Makes the pipeline for pictures of `format`, cropped, unless the one made last is for
    /// the same settings, and the composite for it where bitmaps are burned in; a new one
    /// waits for the GPU to finish with the old.
    pub(super) fn prepare_pipeline(&mut self, format: &Format) -> Result<(), DecodeError> {
        let Some(processing) = self.processing.as_ref() else {
            return Ok(());
        };
        let [_, _, width, height] = format.crop;
        let settings = processing
            .process
            .settings([width, height], format.bit_depth);
        let plan = settings.plan(&processing.limits)?;
        let hdr = processing.process.burn_in_hdr;
        let burn_in = processing
            .process
            .burn_in
            .map(|coding| Target { coding, hdr });
        let same_overlay = processing.overlay.as_ref().map(|(_, m)| *m) == burn_in;
        let same_pipeline = processing.pipeline.as_ref().map(Pipeline::plan) == Some(&plan);
        if same_pipeline && same_overlay {
            return Ok(());
        }
        self.wait_all()?;
        let device = self.device.clone();
        let Some(processing) = self.processing.as_mut() else {
            return Ok(());
        };
        if let Some((mut old, _)) = processing.overlay.take() {
            // SAFETY: the session's device, and everything submitted finished (waited for
            // above), so nothing uses the old composite.
            unsafe { old.destroy(&device) };
        }
        if !same_pipeline {
            // SAFETY: the session's device, and everything submitted finished (waited for
            // above), so nothing uses the pass made for the old pipeline's planes.
            #[cfg(feature = "dolby-vision-5")]
            unsafe {
                processing.dovi.destroy(&device);
            }
            let pipeline = Pipeline::new(&device, &self.memory, plan, processing.tiling)?;
            if let Some(mut old) = processing.pipeline.replace(pipeline) {
                // SAFETY: as above, for the old pipeline.
                unsafe { old.destroy(&device) };
            }
        }
        if let (Some(target), Some(pipeline)) = (burn_in, processing.pipeline.as_ref()) {
            let overlay = Overlay::new(
                &device,
                pipeline,
                target,
                (READBACKS, processing.max_range),
                &processing.limits,
            )?;
            processing.overlay = Some((overlay, target));
        }
        Ok(())
    }

    /// Whether the session's readback buffers hold what `process` puts out for its pictures,
    /// so it may replace the processing the session was opened with.
    pub(super) fn takes(&self, process: &Process) -> bool {
        let room = self.readbacks.iter().map(|r| r.size).min().unwrap_or(0);
        fits(process, self.caps.extent, self.format.bit_depth, room)
    }

    /// Everything copying the picture in `slot` through the pipeline into readback buffer
    /// `readback` needs, checked before a command buffer is begun for it.
    pub(super) fn prepare_processed(
        &self,
        slot: u8,
        readback: usize,
    ) -> Result<Processed, DecodeError> {
        let processing = self
            .processing
            .as_ref()
            .ok_or(DecodeError::Internal("no processing"))?;
        let pipeline = processing
            .pipeline
            .as_ref()
            .ok_or(DecodeError::Internal("no pipeline"))?;
        let target = self
            .readbacks
            .get(readback)
            .ok_or(DecodeError::Internal("no readback buffer"))?;
        let output = pipeline.plan().output;
        if target.size < padded_bytes(&output) {
            return Err(DecodeError::Internal(
                "a picture larger than its readback buffer",
            ));
        }
        let format = self
            .slot_formats
            .get(usize::from(slot))
            .ok_or(DecodeError::Internal("a slot past the session's"))?;
        let (image, layout) = match &self.output {
            Some((image, _)) => (*image, vk::ImageLayout::VIDEO_DECODE_DST_KHR),
            None => (self.dpb, vk::ImageLayout::VIDEO_DECODE_DPB_KHR),
        };
        let [x, y, _, _] = format.crop;
        let first = u32::try_from(readback * 2).unwrap_or(0);
        Ok(Processed {
            source: Source {
                image,
                layer: u32::from(slot),
                layout,
                offset: [x, y],
            },
            target: target.buffer,
            timestamps: processing
                .timestamps
                .map(|(pool, _, _)| Timestamps { pool, first }),
            output,
            #[cfg(feature = "dolby-vision-5")]
            dovi: None,
        })
    }

    /// Records `job`'s copy in, the shader, the composite of `staged` if any, and the copy
    /// out into `commands`. Fails only where the pipeline [`Session::prepare_processed`] found
    /// is gone, recording nothing.
    pub(super) fn record_processed(
        &self,
        commands: vk::CommandBuffer,
        job: &Processed,
        staged: Option<&Staged>,
    ) -> Result<(), DecodeError> {
        let processing = self
            .processing
            .as_ref()
            .ok_or(DecodeError::Internal("no processing"))?;
        let pipeline = processing
            .pipeline
            .as_ref()
            .ok_or(DecodeError::Internal("no pipeline"))?;
        let burn = processing.overlay.as_ref().map(|(o, _)| o).zip(staged);
        if let Some((overlay, staged)) = burn {
            overlay.record_upload(&self.device, commands, staged);
        }
        pipeline.record_from_picture(&self.device, commands, &job.source);
        #[cfg(feature = "dolby-vision-5")]
        let reshaped = super::dovi::record(&processing.dovi, &self.device, commands, job.dovi);
        #[cfg(not(feature = "dolby-vision-5"))]
        let reshaped = false;
        let skip = pipeline.skips(burn.is_some(), reshaped);
        pipeline.record_run(&self.device, commands, job.timestamps, burn, skip);
        pipeline.record_download(&self.device, commands, job.target, skip);
        Ok(())
    }

    /// Packs and stages the bitmaps `overlays` gives for the next picture put out, into
    /// staging buffer `slot`, where bitmaps are burned in; makes room for them first, after
    /// waiting for the GPU, if need be. No submission may be reading that staging buffer.
    pub(super) fn prepare_burn(
        &mut self,
        slot: usize,
        tag: Option<u64>,
        overlays: Option<&mut dyn Overlays>,
    ) -> Result<Option<Staged>, DecodeError> {
        let Some(processing) = self.processing.as_mut() else {
            return Ok(None);
        };
        let index = processing.shown;
        processing.shown += 1;
        let (Some(overlays), Some((overlay, _))) = (overlays, processing.overlay.as_mut()) else {
            return Ok(None);
        };
        let bitmaps = overlays.tagged_bitmaps(index, tag, overlay.size())?;
        let Some(packed) = overlay.pack(&bitmaps)? else {
            return Ok(None);
        };
        if overlay.needs_room(&packed) {
            self.wait_all()?;
        }
        let (device, memory) = (&self.device, &self.memory);
        let overlay = self
            .processing
            .as_mut()
            .and_then(|p| p.overlay.as_mut())
            .map(|(o, _)| o)
            .ok_or(DecodeError::Internal("no composite"))?;
        if overlay.needs_room(&packed) {
            // SAFETY: everything submitted finished (waited for above).
            unsafe { overlay.make_room(device, memory, &packed)? };
        }
        // SAFETY: the caller promises no submission reads staging buffer `slot`.
        let staged = unsafe { overlay.stage(device, memory, slot, &packed, &bitmaps)? };
        Ok(Some(staged))
    }

    /// Adds the shader's time for a picture, from its two timestamps at `first`, once its copy
    /// out has finished.
    pub(super) fn add_shader_time(&mut self, first: u32) -> Result<(), DecodeError> {
        let Some(processing) = self.processing.as_mut() else {
            return Ok(());
        };
        let Some((pool, period, mask)) = processing.timestamps else {
            return Ok(());
        };
        let mut ticks = [0u64; 2];
        // SAFETY: both queries were written by a submission that has finished (the caller
        // waited for it) and not reset since, as its readback buffer isn't used again until its
        // picture is handed on; 64-bit results into an array of two.
        unsafe {
            self.device.get_query_pool_results(
                pool,
                first,
                &mut ticks,
                vk::QueryResultFlags::TYPE_64,
            )
        }
        .map_err(|e| DecodeError::Vulkan("vkGetQueryPoolResults", e.as_raw()))?;
        let [start, end] = ticks.map(|t| t & mask);
        let nanoseconds = end.wrapping_sub(start) & mask;
        processing.shader_time += Duration::from_nanos((nanoseconds as f64 * period) as u64);
        Ok(())
    }
}

/// The valid timestamp bits of queue family `family` of `device`, 0 where it writes none.
pub(super) fn timestamp_bits(
    vulkan: &crate::vulkan::Vulkan,
    device: vk::PhysicalDevice,
    family: u32,
) -> u32 {
    let get = vulkan
        .instance
        .fp_v1_0()
        .get_physical_device_queue_family_properties;
    let blank = vk::QueueFamilyProperties::default();
    let listed = two_calls(&vulkan.limits, MAX_QUEUE_FAMILIES, blank, |count, out| {
        // SAFETY: a physical device of this instance; `count` points to a u32 and `out` is null
        // or points to `*count` structures.
        unsafe { get(device, count, out) };
        vk::Result::SUCCESS
    });
    listed
        .ok()
        .and_then(|l| l.items.get(usize::try_from(family).ok()?).copied())
        .map_or(0, |f| f.timestamp_valid_bits)
}
