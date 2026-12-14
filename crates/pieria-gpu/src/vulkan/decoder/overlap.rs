//! Decoding the next pictures while earlier ones go through the picture shader.
//!
//! Every submission on the session's timeline waits for the one before, so decodes, copies out
//! of the decoded pictures and the fills of concealed frames run in the order the stream's steps
//! give them, and nothing reads a slot while a decode writes it or while another submission
//! has its layout changed. Where a session processes its pictures and its copy queue is of
//! another family than its decode queue (so a queue of its own: a session's device has one
//! queue a family), each picture put out goes in two submissions on the copy queue:
//!
//! - the copy in, from its slot into the pipeline's input planes, on the session's timeline
//!   like any copy out of a slot, so it reads exactly what it would have read had everything
//!   run one after another;
//! - the rest (the bitmaps' upload, Dolby Vision profile 5's pass, the shader and the copy into
//!   the readback buffer) on a second timeline, [`Tail`], after its copy in and after the rest of
//!   the picture put out before it.
//!
//! So the next decode, which waits only for the copy in, runs on the decode queue while the
//! shader runs on the copy queue. The next copy in waits for the last rest as well, as it
//! overwrites the input planes the shader reads: one picture is processed while the next ones
//! decode. The rest touches none of the decoder's pictures, only the pipeline's planes and
//! buffers, the composite's, the pass's, the timestamp queries and the readback buffer, all used
//! on the copy queue alone; the decoded pictures are shared by both families concurrently, as
//! they always were, so no queue family ownership changes hands. A picture is handed on once
//! both timelines have reached it, in the order it was put out.
//!
//! On a device with one queue for both, or without processing, every submission waits for the
//! one before, as it always did.

use ash::vk;

use super::process::Processed;
use super::{Commands, Session};
use crate::decode::DecodeError;
use crate::vulkan::compute::burn::Staged;

/// The second timeline: its semaphore, the count its last submission signals, and the command
/// buffers on the copy queue's family that are submitted to it.
pub(super) struct Tail {
    semaphore: vk::Semaphore,
    submitted: u64,
    commands: Vec<Commands>,
    next: usize,
}

/// A wait for `semaphore` to reach `value`, before anything in the submission.
fn wait(semaphore: vk::Semaphore, value: u64) -> vk::SemaphoreSubmitInfo<'static> {
    vk::SemaphoreSubmitInfo::default()
        .semaphore(semaphore)
        .value(value)
        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
}

impl Session {
    /// Makes the second timeline where the session processes its pictures on a copy queue of
    /// its own.
    pub(super) fn create_tail(&mut self) -> Result<(), DecodeError> {
        let one_queue = self.queues.decode_family == self.queues.copy_family;
        let serial = self.processing.is_none() || one_queue;
        #[cfg(test)]
        let serial = serial || hooks::SERIAL.get();
        if serial {
            return Ok(());
        }
        let commands = self.command_buffers(self.queues.copy_family)?;
        let semaphore = self.new_timeline()?;
        self.tail = Some(Tail {
            semaphore,
            submitted: 0,
            commands,
            next: 0,
        });
        Ok(())
    }

    /// Whether pictures put out are processed on the second timeline.
    pub(super) fn overlaps(&self) -> bool {
        self.tail.is_some()
    }

    /// The wait a copy in adds for the second timeline's last submission, whose shader reads
    /// the input planes the copy overwrites. Nothing else on the session's timeline waits for
    /// it: decodes and the fills of frames inferred for a gap touch only the decoded pictures.
    pub(super) fn tail_wait(&self) -> Option<vk::SemaphoreSubmitInfo<'static>> {
        self.tail.as_ref().map(|t| wait(t.semaphore, t.submitted))
    }

    /// The count the second timeline has reached, 0 where there is none.
    pub(super) fn tail_reached(&self) -> Result<u64, DecodeError> {
        let Some(tail) = &self.tail else {
            return Ok(0);
        };
        // SAFETY: a timeline semaphore of this device.
        unsafe { self.device.get_semaphore_counter_value(tail.semaphore) }
            .map_err(|e| DecodeError::Vulkan("vkGetSemaphoreCounterValue", e.as_raw()))
    }

    /// Waits until the second timeline reaches `value`, a count it was submitted to signal.
    pub(super) fn wait_tail(&self, value: u64) -> Result<(), DecodeError> {
        match &self.tail {
            Some(tail) => self.wait_on(tail.semaphore, value),
            None => Ok(()),
        }
    }

    /// Waits for everything submitted on both timelines to finish.
    pub(super) fn wait_all(&self) -> Result<(), DecodeError> {
        self.wait_for(self.submitted)?;
        match &self.tail {
            Some(tail) => self.wait_on(tail.semaphore, tail.submitted),
            None => Ok(()),
        }
    }

    /// Records `job`'s copy in alone, from its slot into the pipeline's input planes. Fails only
    /// where the pipeline [`Session::prepare_processed`] found is gone, recording nothing.
    pub(super) fn record_copy_in(
        &self,
        commands: vk::CommandBuffer,
        job: &Processed,
    ) -> Result<(), DecodeError> {
        let pipeline = self
            .processing
            .as_ref()
            .and_then(|p| p.pipeline.as_ref())
            .ok_or(DecodeError::Internal("no pipeline"))?;
        pipeline.record_from_picture(&self.device, commands, &job.source);
        Ok(())
    }

    /// Records what [`Session::record_processed`] records after the copy in: the composite's
    /// upload of `staged` if any, Dolby Vision profile 5's pass, the shader and the copy out.
    fn record_rest(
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
        #[cfg(feature = "dolby-vision-5")]
        let reshaped = super::dovi::record(&processing.dovi, &self.device, commands, job.dovi);
        #[cfg(not(feature = "dolby-vision-5"))]
        let reshaped = false;
        let skip = pipeline.skips(burn.is_some(), reshaped);
        pipeline.record_run(&self.device, commands, job.timestamps, burn, skip);
        pipeline.record_download(&self.device, commands, job.target, skip);
        Ok(())
    }

    /// Records the rest of `job` after its copy in, which is done at `copied` on the session's
    /// timeline, and submits it on the second timeline; gives the count it is done at there.
    pub(super) fn submit_rest(
        &mut self,
        job: &Processed,
        staged: Option<&Staged>,
        copied: u64,
    ) -> Result<u64, DecodeError> {
        let tail = self
            .tail
            .as_ref()
            .ok_or(DecodeError::Internal("no second timeline"))?;
        let (index, semaphore, last) = (tail.next, tail.semaphore, tail.submitted);
        let commands = *tail
            .commands
            .get(index)
            .ok_or(DecodeError::Internal("no command buffer"))?;
        self.wait_on(semaphore, commands.done_at)?;
        let buffer = commands.buffer;
        self.begin(buffer)?;
        let recorded = self.record_rest(buffer, job, staged);
        // SAFETY: a command buffer in the recording state, every scope begun in it ended (or
        // nothing recorded, where recording failed: ending it leaves it executable, which the
        // next begin resets).
        let ended = unsafe { self.device.end_command_buffer(buffer) };
        recorded?;
        ended.map_err(|e| DecodeError::Vulkan("vkEndCommandBuffer", e.as_raw()))?;
        let value = last + 1;
        let waits = [wait(self.timeline, copied), wait(semaphore, last)];
        let signal = [vk::SemaphoreSubmitInfo::default()
            .semaphore(semaphore)
            .value(value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(buffer)];
        let submit = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&waits)
            .command_buffer_infos(&buffers)
            .signal_semaphore_infos(&signal);
        // SAFETY: the command buffer was recorded on the copy queue's family and isn't pending
        // (its last submission finished, waited for above). Both waits are for counts already
        // submitted to be signalled: `copied` by the copy in just submitted, `last` by the
        // second timeline's last submission (or its initial 0). The second timeline is
        // signalled one higher than its last submission, so its values only rise
        // (VUID-VkSubmitInfo2-semaphore-03882).
        unsafe {
            self.device
                .queue_submit2(self.queues.copy, &[submit], vk::Fence::null())
        }
        .map_err(|e| DecodeError::Vulkan("vkQueueSubmit2", e.as_raw()))?;
        if let Some(tail) = self.tail.as_mut() {
            tail.submitted = value;
            if let Some(c) = tail.commands.get_mut(index) {
                c.done_at = value;
            }
            tail.next = (index + 1) % tail.commands.len().max(1);
        }
        #[cfg(test)]
        hooks::TAILS.set(hooks::TAILS.get() + 1);
        Ok(value)
    }
}

/// What tests set and count on the GPU test thread, where every session of a test is made.
#[cfg(test)]
pub(super) mod hooks {
    use std::cell::Cell;

    thread_local! {
        /// Sessions opened from now on submit everything one after another, as on one queue.
        pub(in crate::vulkan::decoder) static SERIAL: Cell<bool> = const { Cell::new(false) };
        /// Pictures are handed on only when their readback buffer is wanted again or at the
        /// end, so the ring of readback buffers fills.
        pub(in crate::vulkan::decoder) static HOLD: Cell<bool> = const { Cell::new(false) };
        /// Pictures put out that found their readback buffer still waiting to be handed on.
        pub(in crate::vulkan::decoder) static RING_FULL: Cell<u64> = const { Cell::new(0) };
        /// Pictures whose processing was submitted on the second timeline.
        pub(in crate::vulkan::decoder) static TAILS: Cell<u64> = const { Cell::new(0) };
        /// Submissions on the session's timeline that waited for the second timeline.
        pub(in crate::vulkan::decoder) static TAIL_WAITS: Cell<u64> = const { Cell::new(0) };
        /// Frames inferred for a gap that were filled from another picture.
        pub(in crate::vulkan::decoder) static FILLS: Cell<u64> = const { Cell::new(0) };
    }

    /// What a run with the hooks set counted.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::vulkan::decoder) struct Counts {
        /// Pictures processed on the second timeline.
        pub(in crate::vulkan::decoder) tails: u64,
        /// Pictures put out that found the ring of readback buffers full.
        pub(in crate::vulkan::decoder) ring_full: u64,
        /// Submissions on the session's timeline that waited for the second timeline.
        pub(in crate::vulkan::decoder) tail_waits: u64,
        /// Frames inferred for a gap that were filled.
        pub(in crate::vulkan::decoder) fills: u64,
    }

    /// Puts the hooks back as they were, even where a test fails.
    struct Reset;

    impl Drop for Reset {
        fn drop(&mut self) {
            SERIAL.set(false);
            HOLD.set(false);
        }
    }

    /// Runs `f` with sessions opened in it submitting everything one after another if
    /// `serial`, and pictures held back until their readback buffer is wanted if `hold`; gives
    /// what it gives and what was counted.
    pub(in crate::vulkan::decoder) fn hooked<T>(
        serial: bool,
        hold: bool,
        f: impl FnOnce() -> T,
    ) -> (T, Counts) {
        let _reset = Reset;
        SERIAL.set(serial);
        HOLD.set(hold);
        for counter in [&TAILS, &RING_FULL, &TAIL_WAITS, &FILLS] {
            counter.set(0);
        }
        let out = f();
        let counts = Counts {
            tails: TAILS.get(),
            ring_full: RING_FULL.get(),
            tail_waits: TAIL_WAITS.get(),
            fills: FILLS.get(),
        };
        (out, counts)
    }
}

#[cfg(test)]
mod tests;
