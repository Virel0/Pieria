//! The pictures a [`Processor`] has on the GPU at once: each in a [`Slot`] of its own, handed on
//! in the order they came. While the GPU works on one, the caller readies the next.

use std::collections::VecDeque;

use ash::vk;

use super::{Mapped, Processor, TIMEOUT, blank};
use crate::decode::{DecodeError, Frame};
use crate::picture::burn::Bitmap;

/// The most pictures on the GPU at once: one it works on, one waiting, so it never idles between
/// two, and one whose result the caller copies or whose samples it writes.
pub(super) const IN_FLIGHT: usize = 3;

/// What a picture on the GPU has to itself. The pipeline's images are shared: the GPU does one
/// picture after another ([`Processor::submit`]).
pub(super) struct Slot {
    pub(super) commands: vk::CommandBuffer,
    /// Signalled once the slot's last submission is done; reset for the next one.
    pub(super) fence: vk::Fence,
    pub(super) upload: Mapped,
    pub(super) download: Mapped,
}

/// A picture submitted and not handed on yet.
pub(super) struct Pending {
    slot: usize,
    order: i32,
    tag: Option<u64>,
}

/// The first slot no picture of `pending` holds.
fn free_slot(pending: &VecDeque<Pending>) -> usize {
    (0..)
        .find(|slot| pending.iter().all(|p| p.slot != *slot))
        .unwrap_or(0)
}

impl Processor<'_> {
    /// Submits `picture`, of the settings' input layout, burning `bitmaps` in where
    /// [`Processor::set_burn_in`] asked for it. With [`IN_FLIGHT`] pictures on the GPU already, the
    /// oldest is waited for and handed to `sink` first. A picture of another size is refused, and
    /// the processor goes on; after any other failure but handing a result on, it refuses further
    /// work.
    pub(crate) fn queue(
        &mut self,
        picture: &Frame<'_>,
        bitmaps: &[Bitmap],
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.refuse_broken()?;
        let input = self.pipeline.plan().input;
        if picture.data.len() as u64 != input.frame_bytes() {
            let [width, height] = input.size;
            return Err(DecodeError::Unsupported(format!(
                "a picture of {} bytes, where {width}x{height} at {} bits takes {}",
                picture.data.len(),
                input.bit_depth,
                input.frame_bytes()
            )));
        }
        if self.pending.len() >= IN_FLIGHT {
            self.hand_on(sink)?;
        }
        let result = self.start(picture, bitmaps);
        self.broken |= result.is_err();
        result
    }

    /// Hands the pictures still on the GPU to `sink`, waiting for each.
    pub(crate) fn finish(
        &mut self,
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        while !self.pending.is_empty() {
            self.hand_on(sink)?;
        }
        Ok(())
    }

    /// Refuses work after a failure: a submission that timed out may still be running.
    pub(super) fn refuse_broken(&self) -> Result<(), DecodeError> {
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the processor failed earlier".to_owned(),
            ));
        }
        Ok(())
    }

    /// Copies `picture` into a free slot, made if there is none yet, and submits its work.
    fn start(&mut self, picture: &Frame<'_>, bitmaps: &[Bitmap]) -> Result<(), DecodeError> {
        let slot = free_slot(&self.pending);
        if slot >= self.slots.len() {
            self.add_slot()?;
        }
        let input = self.pipeline.plan().input;
        self.fill_upload(slot, &input, picture.data)?;
        #[cfg(feature = "dolby-vision-5")]
        self.stage_dovi(slot)?;
        let staged = self.stage(slot, bitmaps)?;
        self.submit(slot, staged.as_ref())?;
        self.pending.push_back(Pending {
            slot,
            order: picture.order,
            tag: picture.tag,
        });
        Ok(())
    }

    /// Waits for the oldest picture on the GPU and hands it to `sink`.
    fn hand_on(
        &mut self,
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.refuse_broken()?;
        let Some(Pending { slot, order, tag }) = self.pending.pop_front() else {
            return Ok(());
        };
        let done = self.wait(slot).and_then(|()| self.read_timestamps(slot));
        self.broken |= done.is_err();
        done?;
        let output = self.pipeline.plan().output;
        let taken = self.take_download(slot, &output).map(|data| {
            sink(&Frame {
                size: output.size,
                data,
                order,
                tag,
            })
        });
        match taken {
            Ok(handed) => handed.map_err(|e| DecodeError::Write(e.kind())),
            Err(e) => {
                self.broken = true;
                Err(e)
            }
        }
    }

    /// Waits for every picture on the GPU, so nothing the pictures share is in use; they are
    /// handed on later. After a failure the processor refuses further work.
    pub(super) fn wait_all(&mut self) -> Result<(), DecodeError> {
        let done = self.pending.iter().try_for_each(|p| self.wait(p.slot));
        self.broken |= done.is_err();
        done
    }

    /// Waits for `slot`'s last submission.
    fn wait(&self, slot: usize) -> Result<(), DecodeError> {
        let fence = self.slot(slot)?.fence;
        let timeout = u64::try_from(TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        // SAFETY: a fence of this device, in a submission since it was last reset.
        match unsafe { self.device.wait_for_fences(&[fence], true, timeout) } {
            Ok(()) => Ok(()),
            Err(vk::Result::TIMEOUT) => Err(DecodeError::Timeout),
            Err(e) => Err(DecodeError::Vulkan("vkWaitForFences", e.as_raw())),
        }
    }

    pub(super) fn slot(&self, slot: usize) -> Result<&Slot, DecodeError> {
        self.slots
            .get(slot)
            .ok_or(DecodeError::Internal("no such slot"))
    }

    /// Makes one more slot. What a failure leaves made is freed with the processor.
    pub(super) fn add_slot(&mut self) -> Result<(), DecodeError> {
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(self.pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: a pool of this device; the buffer is freed with it.
        let commands = unsafe { self.device.allocate_command_buffers(&info) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateCommandBuffers", e.as_raw()))?;
        let info = vk::FenceCreateInfo::default();
        // SAFETY: a plain fence, unsignalled; no allocator.
        let fence = unsafe { self.device.create_fence(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateFence", e.as_raw()))?;
        self.slots.push(Slot {
            commands: commands.first().copied().unwrap_or_default(),
            fence,
            upload: blank(),
            download: blank(),
        });
        let (input, output) = (self.pipeline.plan().input, self.pipeline.plan().output);
        let upload = self.mapped(&self.memory, &input, vk::BufferUsageFlags::TRANSFER_SRC)?;
        if let Some(slot) = self.slots.last_mut() {
            slot.upload = upload;
        }
        let download = self.mapped(&self.memory, &output, vk::BufferUsageFlags::TRANSFER_DST)?;
        if let Some(slot) = self.slots.last_mut() {
            slot.download = download;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
