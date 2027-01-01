//! A [`Processor`]'s work for one picture: the buffers written and read on the host, the
//! submission, and freeing everything once it's dropped.

use std::time::Duration;

use ash::vk;

use super::super::burn::Staged;
use super::super::record::Timestamps;
use super::super::{chroma_offset, padded_bytes};
use super::Processor;
use crate::decode::DecodeError;
use crate::picture::Layout;
use crate::picture::burn::Bitmap;

impl Processor<'_> {
    /// Copies `data`, a picture of `layout` with no padding, into the upload buffer of `slot`, one
    /// no picture on the GPU holds, its chroma plane at [`chroma_offset`].
    pub(super) fn fill_upload(
        &mut self,
        slot: usize,
        layout: &Layout,
        data: &[u8],
    ) -> Result<(), DecodeError> {
        let upload = self.slot(slot)?.upload;
        let size = padded_bytes(layout);
        let [width, height] = layout.size.map(u64::from);
        let (Ok(length), Ok(at), Ok(luma)) = (
            usize::try_from(size),
            usize::try_from(chroma_offset(layout)),
            usize::try_from(width * height * layout.sample_bytes()),
        ) else {
            return Err(DecodeError::Internal("a picture larger than memory"));
        };
        if upload.size < size || data.len() < luma {
            return Err(DecodeError::Internal("a picture larger than its buffer"));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped whole for at least
        // `size` bytes (checked above) while the processor lives; the GPU is done with it, as
        // the slot's last submission was waited for before its picture was handed on, and nothing
        // else refers to it.
        let target = unsafe { std::slice::from_raw_parts_mut(upload.pointer, length) };
        let (luma_bytes, chroma_bytes) = data.split_at(luma);
        let (luma_target, rest) = target.split_at_mut(luma);
        luma_target.copy_from_slice(luma_bytes);
        let chroma_target = rest
            .get_mut(at - luma..at - luma + chroma_bytes.len())
            .ok_or(DecodeError::Internal("a chroma plane past its buffer"))?;
        chroma_target.copy_from_slice(chroma_bytes);
        Ok(())
    }

    /// Packs and stages `bitmaps` in `slot` for the composite, where bitmaps are burned in and any
    /// shows, making room for them first.
    pub(super) fn stage(
        &mut self,
        slot: usize,
        bitmaps: &[Bitmap],
    ) -> Result<Option<Staged>, DecodeError> {
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(None);
        };
        let Some(packed) = overlay.pack(bitmaps)? else {
            return Ok(None);
        };
        let grow = overlay.needs_room(&packed);
        if grow {
            self.wait_all()?;
        }
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(None);
        };
        if grow {
            // SAFETY: every submission was just waited for, so the GPU uses nothing of the overlay.
            unsafe { overlay.make_room(&self.device, &self.memory, &packed)? };
        }
        // SAFETY: no picture on the GPU holds the slot, so no pending submission reads its staging
        // buffer.
        let staged = unsafe { overlay.stage(&self.device, &self.memory, slot, &packed, bitmaps)? };
        Ok(Some(staged))
    }

    /// Records the work of the picture in `slot` (with `staged`'s composite, if any), to start
    /// once the pictures submitted before it are done, and submits it.
    pub(super) fn submit(
        &mut self,
        slot: usize,
        staged: Option<&Staged>,
    ) -> Result<(), DecodeError> {
        let d = &self.device;
        let held = self.slot(slot)?;
        let (commands, fence) = (held.commands, held.fence);
        let info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: a command buffer of a pool made with RESET_COMMAND_BUFFER, not pending (the
        // slot's last submission was waited for), so beginning it resets it.
        unsafe { d.begin_command_buffer(commands, &info) }
            .map_err(|e| DecodeError::Vulkan("vkBeginCommandBuffer", e.as_raw()))?;
        after_the_last_picture(d, commands);
        let first = first_query(slot);
        let timestamps = self
            .timestamps
            .map(|(pool, _, _)| Timestamps { pool, first });
        let burn = self.overlay.as_ref().zip(staged);
        if let Some((overlay, staged)) = burn {
            overlay.record_upload(d, commands, staged);
        }
        self.pipeline.record_upload(d, commands, held.upload.buffer);
        #[cfg(feature = "dolby-vision-5")]
        let reshaped = self.record_dovi(commands, slot);
        #[cfg(not(feature = "dolby-vision-5"))]
        let reshaped = false;
        let skip = self.pipeline.skips(burn.is_some(), reshaped);
        self.pipeline
            .record_run(d, commands, timestamps, burn, skip);
        self.pipeline
            .record_download(d, commands, held.download.buffer, skip);
        // SAFETY: a command buffer in the recording state with nothing left open.
        unsafe { d.end_command_buffer(commands) }
            .map_err(|e| DecodeError::Vulkan("vkEndCommandBuffer", e.as_raw()))?;
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let submit = vk::SubmitInfo2::default().command_buffer_infos(&buffers);
        // SAFETY: the slot's last submission is done, so its fence isn't in use.
        unsafe { d.reset_fences(&[fence]) }
            .map_err(|e| DecodeError::Vulkan("vkResetFences", e.as_raw()))?;
        // SAFETY: the fence is unsignalled (just reset) and not in another submission; the
        // command buffer was recorded for this queue's family and isn't
        // pending.
        unsafe { d.queue_submit2(self.queue, &[submit], fence) }
            .map_err(|e| DecodeError::Vulkan("vkQueueSubmit2", e.as_raw()))
    }

    /// Adds the shader's time for the picture in `slot`, from the timestamps around it, to the
    /// total.
    pub(super) fn read_timestamps(&mut self, slot: usize) -> Result<(), DecodeError> {
        let Some((pool, period, mask)) = self.timestamps else {
            return Ok(());
        };
        let mut ticks = [0u64; 2];
        // SAFETY: the slot's two queries were written by its submission, waited for; 64-bit
        // results into an array of two, without waiting or availability.
        unsafe {
            self.device.get_query_pool_results(
                pool,
                first_query(slot),
                &mut ticks,
                vk::QueryResultFlags::TYPE_64,
            )
        }
        .map_err(|e| DecodeError::Vulkan("vkGetQueryPoolResults", e.as_raw()))?;
        let [start, end] = ticks.map(|t| t & mask);
        let nanoseconds = end.wrapping_sub(start) & mask;
        self.shader_time += Duration::from_nanos((nanoseconds as f64 * period) as u64);
        Ok(())
    }

    /// The picture in the download buffer of `slot`, its submission waited for, its chroma plane moved down to follow its luma
    /// plane with no padding.
    pub(super) fn take_download(
        &mut self,
        slot: usize,
        layout: &Layout,
    ) -> Result<&[u8], DecodeError> {
        let (Ok(end), Ok(at), Ok(whole)) = (
            usize::try_from(padded_bytes(layout)),
            usize::try_from(chroma_offset(layout)),
            usize::try_from(layout.frame_bytes()),
        ) else {
            return Err(DecodeError::Internal("a picture larger than memory"));
        };
        let download = self.slot(slot)?.download;
        if download.size < end as u64 {
            return Err(DecodeError::Internal("a picture larger than its buffer"));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped whole for at least
        // `end` bytes; the copy into it finished (its fence was waited for) and a barrier made
        // its writes visible to the host; nothing else reads or writes it until the slot's next
        // submission, after this borrow of the processor ends.
        let data = unsafe { std::slice::from_raw_parts_mut(download.pointer, end) };
        let luma = whole - (end - at);
        if at != luma {
            data.copy_within(at..end, luma);
        }
        Ok(data.get(..whole).unwrap_or_default())
    }
}

/// The first of `slot`'s two timestamp queries.
fn first_query(slot: usize) -> u32 {
    u32::try_from(2 * slot).unwrap_or(0)
}

/// Records that what follows waits for everything submitted before it: every picture uses the
/// pipeline's images and the composite's buffers in turn.
fn after_the_last_picture(device: &ash::Device, commands: vk::CommandBuffer) {
    let all = vk::PipelineStageFlags2::ALL_COMMANDS;
    let access = vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE;
    let barrier = [vk::MemoryBarrier2::default()
        .src_stage_mask(all)
        .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
        .dst_stage_mask(all)
        .dst_access_mask(access)];
    let dependency = vk::DependencyInfo::default().memory_barriers(&barrier);
    // SAFETY: a command buffer in the recording state, outside a render pass, on a device made
    // with synchronization2.
    unsafe { device.cmd_pipeline_barrier2(commands, &dependency) };
}

impl Drop for Processor<'_> {
    fn drop(&mut self) {
        let d = &self.device;
        // SAFETY: waiting for the device has no rule beyond a valid device; afterwards nothing
        // made below is in use. A failure (a lost device) leaves nothing running either.
        let _ = unsafe { d.device_wait_idle() };
        // SAFETY: the device is idle, so nothing uses the pass.
        #[cfg(feature = "dolby-vision-5")]
        unsafe {
            self.destroy_dovi();
        }
        let d = &self.device;
        // SAFETY: everything below was made from this device with no allocator, isn't in use
        // (the device is idle), and is destroyed once, before the device; null handles are
        // ignored. The command buffers go with their pool.
        unsafe {
            if let Some(overlay) = self.overlay.as_mut() {
                overlay.destroy(d);
            }
            self.pipeline.destroy(d);
            for slot in &self.slots {
                self.free(&slot.upload);
                self.free(&slot.download);
                d.destroy_fence(slot.fence, None);
            }
            if let Some((pool, _, _)) = self.timestamps {
                d.destroy_query_pool(pool, None);
            }
            d.destroy_command_pool(self.pool, None);
            d.destroy_device(None);
        }
    }
}
