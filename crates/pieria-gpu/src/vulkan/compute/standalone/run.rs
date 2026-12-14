//! A [`Processor`]'s work for one picture: the buffers written and read on the host, the
//! submission and its wait, and freeing everything once it's dropped.

use std::time::Duration;

use ash::vk;

use super::super::burn::Staged;
use super::super::record::Timestamps;
use super::super::{chroma_offset, padded_bytes};
use super::{Processor, TIMEOUT};
use crate::decode::DecodeError;
use crate::picture::Layout;
use crate::picture::burn::Bitmap;

impl Processor<'_> {
    /// Copies `data`, a picture of `layout` with no padding, into the upload buffer, its chroma
    /// plane at [`chroma_offset`].
    pub(super) fn fill_upload(&mut self, layout: &Layout, data: &[u8]) -> Result<(), DecodeError> {
        let size = padded_bytes(layout);
        let [width, height] = layout.size.map(u64::from);
        let (Ok(length), Ok(at), Ok(luma)) = (
            usize::try_from(size),
            usize::try_from(chroma_offset(layout)),
            usize::try_from(width * height * layout.sample_bytes()),
        ) else {
            return Err(DecodeError::Internal("a picture larger than memory"));
        };
        if self.upload.size < size || data.len() < luma {
            return Err(DecodeError::Internal("a picture larger than its buffer"));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped whole for at least
        // `size` bytes (checked above) while the processor lives; the GPU is done with it, as
        // the last submission was waited for, and nothing else refers to it.
        let target = unsafe { std::slice::from_raw_parts_mut(self.upload.pointer, length) };
        let (luma_bytes, chroma_bytes) = data.split_at(luma);
        let (luma_target, rest) = target.split_at_mut(luma);
        luma_target.copy_from_slice(luma_bytes);
        let chroma_target = rest
            .get_mut(at - luma..at - luma + chroma_bytes.len())
            .ok_or(DecodeError::Internal("a chroma plane past its buffer"))?;
        chroma_target.copy_from_slice(chroma_bytes);
        Ok(())
    }

    /// Packs and stages `bitmaps` for the composite, where bitmaps are burned in and any
    /// shows, making room for them first.
    pub(super) fn stage(&mut self, bitmaps: &[Bitmap]) -> Result<Option<Staged>, DecodeError> {
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(None);
        };
        let Some(packed) = overlay.pack(bitmaps)? else {
            return Ok(None);
        };
        if overlay.needs_room(&packed) {
            // SAFETY: every submission was waited for, so the GPU uses nothing of the overlay.
            unsafe { overlay.make_room(&self.device, &self.memory, &packed)? };
        }
        // SAFETY: as above, so the staging buffer isn't read by a pending submission.
        let staged = unsafe { overlay.stage(&self.device, &self.memory, 0, &packed, bitmaps)? };
        Ok(Some(staged))
    }

    /// Records the picture's work (with `staged`'s composite, if any), submits it and waits
    /// for it.
    pub(super) fn submit(&mut self, staged: Option<&Staged>) -> Result<(), DecodeError> {
        let d = &self.device;
        let info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: a command buffer of a pool made with RESET_COMMAND_BUFFER, not pending (the
        // last submission was waited for), so beginning it resets it.
        unsafe { d.begin_command_buffer(self.commands, &info) }
            .map_err(|e| DecodeError::Vulkan("vkBeginCommandBuffer", e.as_raw()))?;
        let timestamps = self
            .timestamps
            .map(|(pool, _, _)| Timestamps { pool, first: 0 });
        let burn = self.overlay.as_ref().zip(staged);
        if let Some((overlay, staged)) = burn {
            overlay.record_upload(d, self.commands, staged);
        }
        self.pipeline
            .record_upload(d, self.commands, self.upload.buffer);
        #[cfg(feature = "dolby-vision-5")]
        let reshaped = self.record_dovi();
        #[cfg(not(feature = "dolby-vision-5"))]
        let reshaped = false;
        let skip = self.pipeline.skips(burn.is_some(), reshaped);
        self.pipeline
            .record_run(d, self.commands, timestamps, burn, skip);
        self.pipeline
            .record_download(d, self.commands, self.download.buffer, skip);
        // SAFETY: a command buffer in the recording state with nothing left open.
        unsafe { d.end_command_buffer(self.commands) }
            .map_err(|e| DecodeError::Vulkan("vkEndCommandBuffer", e.as_raw()))?;
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(self.commands)];
        let submit = vk::SubmitInfo2::default().command_buffer_infos(&buffers);
        // SAFETY: the fence is unsignalled (reset after each wait) and not in another
        // submission; the command buffer was recorded for this queue's family and isn't
        // pending.
        unsafe { d.queue_submit2(self.queue, &[submit], self.fence) }
            .map_err(|e| DecodeError::Vulkan("vkQueueSubmit2", e.as_raw()))?;
        let timeout = u64::try_from(TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        // SAFETY: a fence of this device, in the submission above.
        match unsafe { d.wait_for_fences(&[self.fence], true, timeout) } {
            Ok(()) => {}
            Err(vk::Result::TIMEOUT) => return Err(DecodeError::Timeout),
            Err(e) => return Err(DecodeError::Vulkan("vkWaitForFences", e.as_raw())),
        }
        // SAFETY: the fence's submission is done, so it isn't in use.
        unsafe { d.reset_fences(&[self.fence]) }
            .map_err(|e| DecodeError::Vulkan("vkResetFences", e.as_raw()))
    }

    /// Adds the shader's time, from the timestamps around it, to the total.
    pub(super) fn read_timestamps(&mut self) -> Result<(), DecodeError> {
        let Some((pool, period, mask)) = self.timestamps else {
            return Ok(());
        };
        let mut ticks = [0u64; 2];
        // SAFETY: both queries of the pool were written by the submission waited for; 64-bit
        // results into an array of two, without waiting or availability.
        unsafe {
            self.device
                .get_query_pool_results(pool, 0, &mut ticks, vk::QueryResultFlags::TYPE_64)
        }
        .map_err(|e| DecodeError::Vulkan("vkGetQueryPoolResults", e.as_raw()))?;
        let [start, end] = ticks.map(|t| t & mask);
        let nanoseconds = end.wrapping_sub(start) & mask;
        self.shader_time += Duration::from_nanos((nanoseconds as f64 * period) as u64);
        Ok(())
    }

    /// The picture in the download buffer, its chroma plane moved down to follow its luma
    /// plane with no padding.
    pub(super) fn take_download(&mut self, layout: &Layout) -> Result<&[u8], DecodeError> {
        let (Ok(end), Ok(at), Ok(whole)) = (
            usize::try_from(padded_bytes(layout)),
            usize::try_from(chroma_offset(layout)),
            usize::try_from(layout.frame_bytes()),
        ) else {
            return Err(DecodeError::Internal("a picture larger than memory"));
        };
        if self.download.size < end as u64 {
            return Err(DecodeError::Internal("a picture larger than its buffer"));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped whole for at least
        // `end` bytes; the copy into it finished (its fence was waited for) and a barrier made
        // its writes visible to the host; nothing else reads or writes it until the next
        // submission, after this borrow ends.
        let data = unsafe { std::slice::from_raw_parts_mut(self.download.pointer, end) };
        let luma = whole - (end - at);
        if at != luma {
            data.copy_within(at..end, luma);
        }
        Ok(data.get(..whole).unwrap_or_default())
    }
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
        // ignored. The command buffer goes with its pool.
        unsafe {
            if let Some(overlay) = self.overlay.as_mut() {
                overlay.destroy(d);
            }
            self.pipeline.destroy(d);
            self.free(&self.upload);
            self.free(&self.download);
            if let Some((pool, _, _)) = self.timestamps {
                d.destroy_query_pool(pool, None);
            }
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.pool, None);
            d.destroy_device(None);
        }
    }
}
