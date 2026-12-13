//! Recording and submitting the work: each picture's decode on the decode queue, and each
//! picture's copy out on the copy queue, in the order the stream's steps give. Every submission
//! waits for the one before through the timeline semaphore, so the GPU does them one after
//! another while the host reads the next pictures' slices and hands on earlier pictures; where
//! pictures are processed on a queue of their own, the processing after each copy in runs on a
//! second timeline beside them ([`super::overlap`]).

use ash::vk;

use super::{Pending, Picture, Session, Sink};
use crate::decode::{DecodeError, Format};
use crate::picture::burn::Overlays;

/// One layer of a picture image, all planes.
pub(super) fn layer_range(layer: u32, count: u32) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: layer,
        layer_count: count,
    }
}

/// Whether pictures of `job` can be decoded by a session opened for `session`: the same
/// codec, profile, bit depth and picture layout, and no larger in any way.
pub(super) fn fits(job: &Format, session: &Format) -> bool {
    job.codec == session.codec
        && job.profile_idc == session.profile_idc
        && job.bit_depth == session.bit_depth
        && job.interlaced == session.interlaced
        && job.coded_extent[0] <= session.coded_extent[0]
        && job.coded_extent[1] <= session.coded_extent[1]
        && job.slots <= session.slots
        && job.references <= session.references
}

impl Session {
    /// The count the GPU has reached.
    fn reached(&self) -> Result<u64, DecodeError> {
        // SAFETY: a timeline semaphore of this device.
        unsafe { self.device.get_semaphore_counter_value(self.timeline) }
            .map_err(|e| DecodeError::Vulkan("vkGetSemaphoreCounterValue", e.as_raw()))
    }

    /// The next command buffer for the decode queue or the copy queue, once the GPU is done
    /// with its last use, begun for one submission.
    fn begin_commands(&mut self, decode: bool) -> Result<(usize, vk::CommandBuffer), DecodeError> {
        let (ring, next) = if decode {
            (&self.decode_commands, self.next_decode)
        } else {
            (&self.copy_commands, self.next_copy)
        };
        let commands = *ring
            .get(next)
            .ok_or(DecodeError::Internal("no command buffer"))?;
        self.wait_for(commands.done_at)?;
        if decode {
            // Its query is reset when it's recorded again: its last decode's status is read
            // first.
            self.check_statuses(commands.done_at)?;
        }
        self.begin(commands.buffer)?;
        Ok((next, commands.buffer))
    }

    /// Begins `buffer` for one submission: one of the session's command buffers whose last
    /// submission has finished.
    pub(super) fn begin(&self, buffer: vk::CommandBuffer) -> Result<(), DecodeError> {
        let info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: a command buffer of a pool made with RESET_COMMAND_BUFFER, so beginning it
        // resets it; its last submission has finished (the caller waited for it), so it isn't
        // pending.
        unsafe { self.device.begin_command_buffer(buffer, &info) }
            .map_err(|e| DecodeError::Vulkan("vkBeginCommandBuffer", e.as_raw()))
    }

    /// Ends and submits `buffer`, number `index` of its ring, after everything submitted
    /// before it on the session's timeline, and if `after_tail` (a copy into the pipeline's
    /// input planes) on the second timeline too; gives the count at which it is done.
    fn submit(
        &mut self,
        decode: bool,
        index: usize,
        buffer: vk::CommandBuffer,
        after_tail: bool,
    ) -> Result<u64, DecodeError> {
        // SAFETY: a command buffer in the recording state, every scope begun in it ended.
        unsafe { self.device.end_command_buffer(buffer) }
            .map_err(|e| DecodeError::Vulkan("vkEndCommandBuffer", e.as_raw()))?;
        let value = self.submitted + 1;
        let mut wait = vec![
            vk::SemaphoreSubmitInfo::default()
                .semaphore(self.timeline)
                .value(self.submitted)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
        ];
        if after_tail {
            let tail = self.tail_wait();
            #[cfg(test)]
            if tail.is_some() {
                let waits = &super::overlap::hooks::TAIL_WAITS;
                waits.set(waits.get() + 1);
            }
            wait.extend(tail);
        }
        let signal = [vk::SemaphoreSubmitInfo::default()
            .semaphore(self.timeline)
            .value(value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(buffer)];
        let submit = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&wait)
            .command_buffer_infos(&buffers)
            .signal_semaphore_infos(&signal);
        let queue = if decode {
            self.queues.decode
        } else {
            self.queues.copy
        };
        // SAFETY: the command buffer was recorded on this queue's family and isn't pending. The
        // timeline semaphore is waited for at the value the last submission signals and
        // signalled one higher, so its values only rise
        // (VUID-VkSubmitInfo2-semaphore-03882); every wait has a signal submitted before it,
        // the second timeline's at the count its last submission signals.
        unsafe {
            self.device
                .queue_submit2(queue, &[submit], vk::Fence::null())
        }
        .map_err(|e| DecodeError::Vulkan("vkQueueSubmit2", e.as_raw()))?;
        self.submitted = value;
        let (ring, next) = if decode {
            (&mut self.decode_commands, &mut self.next_decode)
        } else {
            (&mut self.copy_commands, &mut self.next_copy)
        };
        if let Some(commands) = ring.get_mut(index) {
            commands.done_at = value;
        }
        *next = (index + 1) % ring.len().max(1);
        Ok(value)
    }

    /// Decodes `job` into its slot.
    pub(super) fn decode<P: Picture + ?Sized>(
        &mut self,
        job: &P,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        let format = *job.format();
        if !fits(&format, &self.format) {
            return Err(DecodeError::Unsupported(
                "the stream changes to a profile or size the GPU session wasn't opened for"
                    .to_owned(),
            ));
        }
        // A later sequence passes the same checks as the first: its level (an unnamed one would
        // leave its SPS out of the session parameters) and the device's smallest size.
        super::probe::fit(&self.caps.answer, &format)?;
        job.check(self)?;
        job.hold_parameter_sets(self)?;
        let k = self.next_bitstream;
        let range = self.fill_bitstream(k, job.bitstream())?;
        let (index, buffer) = self.begin_commands(true)?;
        if !self.started {
            self.record_layouts(buffer);
        }
        let source = self
            .bitstreams
            .get(k)
            .map(|b| b.mapped.buffer)
            .unwrap_or_default();
        let recorded = job.recorded(self, source, range);
        self.record_status_reset(buffer, index);
        super::coding::record(self, buffer, &recorded, self.status_query(index));
        let value = self.submit(true, index, buffer, false)?;
        self.awaiting_status(index, value);
        // The structures the decode names live until the GPU is done with its command buffer:
        // the last ones kept for this buffer are dropped now, its earlier use having finished.
        if let Some(kept) = self.recorded.get_mut(index) {
            *kept = Some(recorded);
        }
        self.started = true;
        if let Some(b) = self.bitstreams.get_mut(k) {
            b.done_at = value;
        }
        self.next_bitstream = (k + 1) % self.bitstreams.len().max(1);
        if let Some(f) = self.slot_formats.get_mut(usize::from(job.slot())) {
            *f = format;
        }
        self.hand_on(sink, false)
    }

    /// Writes `data` into bitstream buffer `k`, once the GPU is done with it, growing it if
    /// it's too small; gives the range to decode, `data` padded with zeros to the driver's size
    /// alignment.
    fn fill_bitstream(&mut self, k: usize, data: &[u8]) -> Result<u64, DecodeError> {
        let done_at = self.bitstreams.get(k).map_or(0, |b| b.done_at);
        self.wait_for(done_at)?;
        let range = (data.len() as u64).next_multiple_of(self.caps.size_alignment);
        if self
            .bitstreams
            .get(k)
            .is_some_and(|b| b.mapped.size < range)
        {
            let bigger = self.bitstream(range.saturating_mul(2))?;
            if let Some(old) = self.bitstreams.get_mut(k) {
                let old = std::mem::replace(old, bigger);
                // SAFETY: a buffer and memory of this device, which the GPU is done with (its
                // last decode was waited for above), each destroyed once.
                unsafe {
                    self.device.destroy_buffer(old.mapped.buffer, None);
                    self.device.free_memory(old.memory, None);
                }
            }
        }
        let b = self
            .bitstreams
            .get(k)
            .ok_or(DecodeError::Internal("no bitstream buffer"))?;
        let length = usize::try_from(range).unwrap_or(0);
        if b.mapped.size < range {
            return Err(DecodeError::Internal("a bitstream buffer too small"));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped from offset 0 for
        // at least `range` bytes (its size, checked above, which its memory covers), and stays
        // mapped while it lives. The GPU is done with it (waited for above) and nothing else
        // refers to it.
        let target = unsafe { std::slice::from_raw_parts_mut(b.mapped.pointer, length) };
        let (bytes, padding) = target.split_at_mut(data.len().min(length));
        bytes.copy_from_slice(data.get(..bytes.len()).unwrap_or(&[]));
        padding.fill(0);
        Ok(range)
    }

    /// Puts every picture in the layout it's used in, before the first decode.
    fn record_layouts(&self, buffer: vk::CommandBuffer) {
        let slots = u32::from(self.format.slots);
        let mut barriers = vec![
            vk::ImageMemoryBarrier2::default()
                .dst_stage_mask(vk::PipelineStageFlags2::VIDEO_DECODE_KHR)
                .dst_access_mask(
                    vk::AccessFlags2::VIDEO_DECODE_READ_KHR
                        | vk::AccessFlags2::VIDEO_DECODE_WRITE_KHR,
                )
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::VIDEO_DECODE_DPB_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.dpb)
                .subresource_range(layer_range(0, slots)),
        ];
        if let Some((image, _)) = &self.output {
            barriers.push(
                vk::ImageMemoryBarrier2::default()
                    .dst_stage_mask(vk::PipelineStageFlags2::VIDEO_DECODE_KHR)
                    .dst_access_mask(vk::AccessFlags2::VIDEO_DECODE_WRITE_KHR)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::VIDEO_DECODE_DST_KHR)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(*image)
                    .subresource_range(layer_range(0, slots)),
            );
        }
        let dependency = vk::DependencyInfo::default().image_memory_barriers(&barriers);
        // SAFETY: recording on the decode queue, whose family supports the video decode stage
        // and accesses named; the images are this device's, every layer of each, not yet used
        // (UNDEFINED discards nothing that matters), and shared concurrently or owned by this
        // family, so no ownership transfer is needed.
        unsafe { self.device.cmd_pipeline_barrier2(buffer, &dependency) };
    }

    /// Copies the picture in `slot` out, the next in output order, to hand on once it's done.
    pub(super) fn output(
        &mut self,
        slot: u8,
        (order, tag): (i32, Option<u64>),
        sink: &mut Sink<'_>,
        overlays: Option<&mut dyn Overlays>,
    ) -> Result<(), DecodeError> {
        let format = *self
            .slot_formats
            .get(usize::from(slot))
            .ok_or(DecodeError::Internal("a slot past the session's"))?;
        let r = self.next_readback;
        while self.pending.iter().any(|p| p.readback == r) {
            #[cfg(test)]
            super::overlap::hooks::RING_FULL.set(super::overlap::hooks::RING_FULL.get() + 1);
            self.hand_on_one(sink)?;
        }
        self.prepare_pipeline(&format)?;
        // Everything that can fail is checked before the command buffer is begun, so a failure
        // never leaves one recording.
        let job = match self.processing {
            Some(_) => Some(self.prepare_processed(slot, r)?),
            None => None,
        };
        // Dolby Vision profile 5's parameters go in buffer `r`, which nothing in flight uses.
        #[cfg(feature = "dolby-vision-5")]
        let job = match job {
            Some(mut job) => {
                job.dovi = self.prepare_dovi(r)?.then_some(r);
                Some(job)
            }
            None => None,
        };
        let staged = self.prepare_burn(r, tag, overlays)?;
        let (index, buffer) = self.begin_commands(false)?;
        let [_, _, width, height] = format.crop;
        let overlaps = self.overlaps();
        let (size, bytes, query) = match job {
            Some(job) => {
                let recorded = if overlaps {
                    self.record_copy_in(buffer, &job)
                } else {
                    self.record_processed(buffer, &job, staged.as_ref())
                };
                if let Err(e) = recorded {
                    // SAFETY: a command buffer in the recording state with nothing recorded;
                    // ending it leaves it executable, which the next begin resets.
                    let _ = unsafe { self.device.end_command_buffer(buffer) };
                    return Err(e);
                }
                let first = job.timestamps.map(|t| t.first);
                (job.output.size, job.output.sample_bytes(), first)
            }
            None => {
                super::coding::record_copy(self, buffer, slot, r, &format);
                ([width, height], self.profile.sample_bytes(), None)
            }
        };
        let done_at = self.submit(false, index, buffer, true)?;
        // The rest of the picture's processing, where it runs beside later decodes. Should this
        // fail, the copy in alone was submitted, and the decoder refuses to go on.
        let tail_at = match job {
            Some(job) if overlaps => Some(self.submit_rest(&job, staged.as_ref(), done_at)?),
            _ => None,
        };
        self.pending.push_back(Pending {
            readback: r,
            done_at,
            tail_at,
            order,
            tag,
            size,
            bytes,
            query,
        });
        self.next_readback = (r + 1) % self.readbacks.len().max(1);
        Ok(())
    }

    /// Fills the frame inferred for a gap in slot `to` with the picture in slot `from`, where
    /// the driver lets DPB pictures be copied; elsewhere the frame keeps what its slot held.
    pub(super) fn conceal(&mut self, from: u8, to: u8) -> Result<(), DecodeError> {
        let slots = self.format.slots;
        if !self.caps.conceal || !self.started || from >= slots || to >= slots || from == to {
            return Ok(());
        }
        let (index, buffer) = self.begin_commands(false)?;
        super::coding::record_conceal(self, buffer, from, to);
        // The fill copies between slots, which the second timeline never touches, so it waits
        // only for the session's timeline.
        self.submit(false, index, buffer, false)?;
        #[cfg(test)]
        super::overlap::hooks::FILLS.set(super::overlap::hooks::FILLS.get() + 1);
        Ok(())
    }

    /// Hands on the pictures copied out, in order: all of them if `all`, else those the GPU
    /// has already copied.
    pub(super) fn hand_on(&mut self, sink: &mut Sink<'_>, all: bool) -> Result<(), DecodeError> {
        #[cfg(test)]
        if !all && super::overlap::hooks::HOLD.get() {
            return Ok(());
        }
        let mut reached = self.reached()?;
        let mut tail_reached = self.tail_reached()?;
        while let Some(front) = self.pending.front().copied() {
            let tail_done = front.tail_at.is_none_or(|t| t <= tail_reached);
            if !all && (front.done_at > reached || !tail_done) {
                break;
            }
            self.hand_on_one(sink)?;
            reached = reached.max(front.done_at);
            tail_reached = tail_reached.max(front.tail_at.unwrap_or(0));
        }
        Ok(())
    }

    /// Waits for the first picture being copied out and hands it on.
    fn hand_on_one(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(p) = self.pending.pop_front() else {
            return Ok(());
        };
        self.wait_for(p.done_at)?;
        if let Some(tail_at) = p.tail_at {
            self.wait_tail(tail_at)?;
        }
        // Every decode before the copy finished with it; none may have failed.
        self.check_statuses(p.done_at)?;
        if let Some(first) = p.query {
            self.add_shader_time(first)?;
        }
        let readback = self
            .readbacks
            .get(p.readback)
            .ok_or(DecodeError::Internal("no readback buffer"))?;
        let bytes = p.bytes;
        let luma = u64::from(p.size[0]) * u64::from(p.size[1]) * bytes;
        let chroma_at = super::coding::chroma_offset(p.size, bytes);
        let chroma = super::coding::chroma_bytes(p.size, bytes);
        let end = chroma_at + chroma;
        let (Ok(luma), Ok(chroma_at), Ok(chroma), Ok(end)) = (
            usize::try_from(luma),
            usize::try_from(chroma_at),
            usize::try_from(chroma),
            usize::try_from(end),
        ) else {
            return Err(DecodeError::Internal("a picture larger than memory"));
        };
        if end as u64 > readback.size {
            return Err(DecodeError::Internal(
                "a picture larger than its readback buffer",
            ));
        }
        // SAFETY: the buffer's memory is host-visible and coherent, mapped from offset 0 for
        // its size, which `end` doesn't pass. The copy that wrote it finished (its count was
        // waited for) and a barrier made its writes visible to the host; nothing else reads or
        // writes the buffer until it's submitted again, after this, so it may be changed here.
        let data = unsafe { std::slice::from_raw_parts_mut(readback.pointer, end) };
        // A picture of odd width and height has its chroma plane a few bytes after its luma
        // plane: moved down, the two are packed with no padding.
        if chroma_at != luma {
            data.copy_within(chroma_at..end, luma);
        }
        let frame = crate::decode::Frame {
            size: p.size,
            data: data.get(..luma + chroma).unwrap_or_default(),
            order: p.order,
            tag: p.tag,
        };
        sink(&frame).map_err(|e| DecodeError::Write(e.kind()))
    }
}
