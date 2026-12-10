//! Decoded pictures through the picture shader on their way out, so they never leave the GPU
//! between decoding and processing: each picture is copied from its slot into the pipeline's
//! input planes, the shader runs, and its output planes are copied into a readback buffer, all in
//! the one submission on the copy queue, which computes where a session processes pictures.

use std::time::Duration;

use ash::vk;
use pieria_core::Limits;

use super::{READBACKS, Session};
use crate::decode::{DecodeError, Format};
use crate::picture::{Layout, Process};
use crate::vulkan::compute::record::{Source, Timestamps};
use crate::vulkan::compute::{Pipeline, padded_bytes};
use crate::vulkan::{MAX_QUEUE_FAMILIES, two_calls};

/// What a session processes its pictures with.
pub(crate) struct Processing {
    pub(super) process: Process,
    /// The pipeline for the last pictures' size and depth, made when the first comes out.
    pipeline: Option<Pipeline>,
    limits: Limits,
    /// Two timestamp queries for each readback buffer (whose picture is handed on before the
    /// buffer is used again), nanoseconds per tick and the mask of valid bits, where the copy
    /// family writes timestamps.
    timestamps: Option<(vk::QueryPool, f64, u64)>,
    shader_time: Duration,
}

impl Processing {
    pub(super) fn new(process: Process, limits: Limits) -> Self {
        Self {
            process,
            pipeline: None,
            limits,
            timestamps: None,
            shader_time: Duration::ZERO,
        }
    }

    /// The GPU time spent in the shader so far, where the copy queue writes timestamps.
    pub(super) fn shader_time(&self) -> Option<Duration> {
        self.timestamps.map(|_| self.shader_time)
    }

    /// The largest picture the shader puts out for pictures of up to `extent` at `bit_depth`,
    /// as a readback buffer must hold it.
    pub(super) fn largest_output(&self, extent: [u32; 2], bit_depth: u8) -> u64 {
        let settings = self.process.settings(extent, bit_depth);
        padded_bytes(&settings.output)
    }

    /// Destroys the pipeline and the query pool.
    ///
    /// # Safety
    ///
    /// `device` is the session's, and nothing submitted is pending.
    pub(super) unsafe fn destroy(&mut self, device: &ash::Device) {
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

    /// Makes the pipeline for pictures of `format`, cropped, unless the one made last is for
    /// the same settings; a new one waits for the GPU to finish with the old.
    pub(super) fn prepare_pipeline(&mut self, format: &Format) -> Result<(), DecodeError> {
        let Some(processing) = self.processing.as_ref() else {
            return Ok(());
        };
        let [_, _, width, height] = format.crop;
        let settings = processing
            .process
            .settings([width, height], format.bit_depth);
        let plan = settings.plan(&processing.limits)?;
        if processing.pipeline.as_ref().map(Pipeline::plan) == Some(&plan) {
            return Ok(());
        }
        self.wait_for(self.submitted)?;
        let pipeline = Pipeline::new(&self.device, &self.memory, plan)?;
        let device = self.device.clone();
        if let Some(processing) = self.processing.as_mut()
            && let Some(mut old) = processing.pipeline.replace(pipeline)
        {
            // SAFETY: the session's device, and everything submitted finished (waited for
            // above), so nothing uses the old pipeline.
            unsafe { old.destroy(&device) };
        }
        Ok(())
    }

    /// Records copying the picture in `slot` into the pipeline, running the shader and copying
    /// its output into readback buffer `readback`, with timestamps in that buffer's queries.
    /// Gives the output's layout and the first query, if timed.
    pub(super) fn record_processed(
        &self,
        commands: vk::CommandBuffer,
        slot: u8,
        readback: usize,
    ) -> Result<(Layout, Option<u32>), DecodeError> {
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
        let source = Source {
            image,
            layer: u32::from(slot),
            layout,
            offset: [x, y],
        };
        let first = u32::try_from(readback * 2).unwrap_or(0);
        let timestamps = processing
            .timestamps
            .map(|(pool, _, _)| Timestamps { pool, first });
        pipeline.record_from_picture(&self.device, commands, &source);
        pipeline.record_run(&self.device, commands, timestamps);
        pipeline.record_download(&self.device, commands, target.buffer);
        Ok((output, timestamps.map(|t| t.first)))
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
