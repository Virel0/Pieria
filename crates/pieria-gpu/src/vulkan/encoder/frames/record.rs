//! Recording and submitting one picture: the copy into the source image on the transfer queue,
//! then the encode on the encode queue, which waits for the copy through the slot's semaphore.

use std::ptr;

use ash::vk;

use super::super::av1::ffi;
use super::coding::Recorded;
use super::{Encoder, Slot};
use crate::encode::{EncodeError, Picture, RateControl, av1};

/// The video buffer verifier's size for CBR and VBR, and how full it starts.
const VIRTUAL_BUFFER_MS: u32 = 1_000;
const INITIAL_VIRTUAL_BUFFER_MS: u32 = 500;

fn colour_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}

impl Encoder<'_> {
    /// Records and submits the copy and the encode of the picture at `position` in slot `k`.
    pub(super) fn submit(
        &mut self,
        k: usize,
        position: u32,
        picture: &Picture,
    ) -> Result<(), EncodeError> {
        self.check_av1(position, picture)?;
        let slot = self
            .slots
            .get(k)
            .ok_or(EncodeError::Output("no such slot"))?;
        let (transfer, encode, copied, encoded) = (
            slot.transfer_commands,
            slot.encode_commands,
            slot.copied,
            slot.encoded,
        );
        self.record_copy(slot)?;
        let recorded = self.record_encode(slot, k, position, picture)?;
        // The structures the encode names live until the GPU is done with its command buffer:
        // the ones kept for this slot's last encode are dropped now, its fence having been
        // waited for before the slot was filled again.
        if let Some(slot) = self.slots.get_mut(k) {
            slot.recorded = Some(recorded);
        }
        let d = &self.device;
        let copy_commands = [vk::CommandBufferSubmitInfo::default().command_buffer(transfer)];
        let signal = [vk::SemaphoreSubmitInfo::default()
            .semaphore(copied)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let copy = vk::SubmitInfo2::default()
            .command_buffer_infos(&copy_commands)
            .signal_semaphore_infos(&signal);
        // SAFETY: the command buffer was just recorded on the transfer family's pool and isn't
        // pending (the slot's last encode, which waited for its last copy, was waited for).
        // The semaphore is unsignalled: its last signal was waited on by that encode.
        unsafe { d.queue_submit2(self.queues.transfer, &[copy], vk::Fence::null()) }
            .map_err(|e| EncodeError::Vulkan("vkQueueSubmit2", e.as_raw()))?;
        let wait = [vk::SemaphoreSubmitInfo::default()
            .semaphore(copied)
            .stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)];
        let encode_commands = [vk::CommandBufferSubmitInfo::default().command_buffer(encode)];
        let run = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&wait)
            .command_buffer_infos(&encode_commands);
        // SAFETY: the fence isn't in use (the slot's last encode was waited for), so it may be
        // reset (VUID-vkResetFences-pFences-01123), then given to this submission. The command
        // buffer was just recorded on the encode family's pool; the semaphore wait matches the
        // signal submitted just before, and the encode queue supports the video encode stage.
        unsafe {
            d.reset_fences(&[encoded])
                .and_then(|()| d.queue_submit2(self.queues.encode, &[run], encoded))
        }
        .map_err(|e| EncodeError::Vulkan("vkQueueSubmit2", e.as_raw()))?;
        if let Some(slot) = self.slots.get_mut(k) {
            slot.busy = true;
        }
        self.started = true;
        self.dpb_ready = true;
        Ok(())
    }

    /// For AV1, checks the frame at `position` before anything of it is recorded
    /// ([`av1::check_frame`]), and that it uses the DPB slots `picture` binds.
    fn check_av1(&self, position: u32, picture: &Picture) -> Result<(), EncodeError> {
        let Some(tools) = self.plan.av1.filter(|_| self.plan.codec.is_av1()) else {
            return Ok(());
        };
        let f = av1::frame(position, tools.caps.single_reference_name_mask);
        av1::check_frame(&f, self.plan.settings.rate_control, &tools)?;
        if f.setup_slot != picture.setup_slot || f.reference_slot != picture.reference_slot {
            return Err(EncodeError::Output(
                "a frame planned in other slots than bound",
            ));
        }
        Ok(())
    }

    /// Copies the staging buffer's planes into the source image and leaves it in the layout
    /// the encoder reads.
    fn record_copy(&self, slot: &Slot) -> Result<(), EncodeError> {
        let d = &self.device;
        let cmd = slot.transfer_commands;
        let [width, height] = self.plan.coded_extent;
        let sample_bytes = if self.plan.codec.ten_bit() { 2 } else { 1 };
        let to_copy = vk::ImageMemoryBarrier2::default()
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(slot.source)
            .subresource_range(colour_range());
        let to_encode = to_copy
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_access_mask(vk::AccessFlags2::NONE)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::VIDEO_ENCODE_SRC_KHR);
        let plane = |aspect, offset, w, h| vk::BufferImageCopy {
            buffer_offset: offset,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image_subresource: vk::ImageSubresourceLayers {
                aspect_mask: aspect,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            },
            image_offset: vk::Offset3D::default(),
            image_extent: vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            },
        };
        let regions = [
            plane(vk::ImageAspectFlags::PLANE_0, 0, width, height),
            plane(
                vk::ImageAspectFlags::PLANE_1,
                u64::from(width) * u64::from(height) * sample_bytes,
                width / 2,
                height / 2,
            ),
        ];
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the command buffer comes from a pool that allows resetting it and isn't
        // pending. The barriers name the whole source image (colour, as it isn't disjoint),
        // which is shared concurrently, so no ownership transfer; the first discards its
        // contents, as the copy replaces them all. The copy fills each plane whole from the
        // staging buffer, which holds the luma plane then the chroma plane at the planned size,
        // at offsets that are multiples of each plane's texel size, so a transfer queue's
        // granularity is met however coarse (whole subresources).
        unsafe {
            d.begin_command_buffer(cmd, &begin)
                .map_err(|e| EncodeError::Vulkan("vkBeginCommandBuffer", e.as_raw()))?;
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&[to_copy]),
            );
            d.cmd_copy_buffer_to_image(
                cmd,
                slot.staging.buffer,
                slot.source,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &regions,
            );
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&[to_encode]),
            );
            d.end_command_buffer(cmd)
        }
        .map_err(|e| EncodeError::Vulkan("vkEndCommandBuffer", e.as_raw()))
    }

    /// Records the encode of `picture` from slot `k`'s source image into its bitstream buffer,
    /// and gives the structures the encode names, to keep until the GPU is done with it.
    fn record_encode(
        &self,
        slot: &Slot,
        k: usize,
        position: u32,
        picture: &Picture,
    ) -> Result<Box<Recorded>, EncodeError> {
        let d = &self.device;
        let cmd = slot.encode_commands;
        let query = u32::try_from(k).unwrap_or(0);
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the command buffer comes from the encode family's pool, which allows
        // resetting it, and isn't pending. The barrier orders this encode's use of the DPB
        // after every earlier one on this queue (the first time, it puts both layers in the
        // DPB layout, discarding nothing worth keeping). Resetting the query happens outside
        // a video coding scope, as it must.
        unsafe {
            d.begin_command_buffer(cmd, &begin)
                .map_err(|e| EncodeError::Vulkan("vkBeginCommandBuffer", e.as_raw()))?;
            self.dpb_barrier(cmd);
            d.cmd_reset_query_pool(cmd, self.query_pool, query, 1);
        }
        let recorded = self.record_coding(cmd, slot, query, position, picture);
        let to_host = vk::BufferMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
            .src_access_mask(vk::AccessFlags2::VIDEO_ENCODE_WRITE_KHR)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(slot.bitstream.buffer)
            .offset(0)
            .size(vk::WHOLE_SIZE);
        // SAFETY: outside the video coding scope; the barrier makes the encoder's writes to the
        // bitstream visible to the host, which reads them after waiting for the fence.
        unsafe {
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().buffer_memory_barriers(&[to_host]),
            );
            d.end_command_buffer(cmd)
        }
        .map_err(|e| EncodeError::Vulkan("vkEndCommandBuffer", e.as_raw()))?;
        Ok(recorded)
    }

    /// The barrier before each encode: the DPB's two layers into the DPB layout the first
    /// time, and every later time a dependency on the encodes before.
    ///
    /// # Safety
    ///
    /// `cmd` is recording, outside a video coding scope, on the encode queue's family.
    unsafe fn dpb_barrier(&self, cmd: vk::CommandBuffer) {
        let access =
            vk::AccessFlags2::VIDEO_ENCODE_READ_KHR | vk::AccessFlags2::VIDEO_ENCODE_WRITE_KHR;
        let stage = vk::PipelineStageFlags2::VIDEO_ENCODE_KHR;
        if self.dpb_ready {
            let barrier = vk::MemoryBarrier2::default()
                .src_stage_mask(stage)
                .src_access_mask(access)
                .dst_stage_mask(stage)
                .dst_access_mask(access);
            let info =
                vk::DependencyInfo::default().memory_barriers(std::slice::from_ref(&barrier));
            // SAFETY: as the caller promises; stages and accesses the encode queue supports.
            unsafe { self.device.cmd_pipeline_barrier2(cmd, &info) };
        } else {
            let barrier = vk::ImageMemoryBarrier2::default()
                .dst_stage_mask(stage)
                .dst_access_mask(access)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::VIDEO_ENCODE_DPB_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.dpb)
                .subresource_range(vk::ImageSubresourceRange {
                    layer_count: 2,
                    ..colour_range()
                });
            let info =
                vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&barrier));
            // SAFETY: as the caller promises; the DPB image has two layers and is used by the
            // encode family alone.
            unsafe { self.device.cmd_pipeline_barrier2(cmd, &info) };
        }
    }
}

/// The rate control state: the mode, and for CBR and VBR one layer at the planned bitrates and
/// frame rate (with the codec's layer structure, leaving QPs to the driver) and the codec's
/// group of pictures. Pointers go between the members, so it's built in place by
/// [`RateState::link`] and must not move after.
pub(super) struct RateState {
    hevc: bool,
    av1: bool,
    pub(super) av1_layer: ffi::RateControlLayerInfo,
    pub(super) av1_info: ffi::RateControlInfo,
    pub(super) h264_layer: vk::VideoEncodeH264RateControlLayerInfoKHR<'static>,
    pub(super) h265_layer: vk::VideoEncodeH265RateControlLayerInfoKHR<'static>,
    pub(super) layer: vk::VideoEncodeRateControlLayerInfoKHR<'static>,
    pub(super) h264: vk::VideoEncodeH264RateControlInfoKHR<'static>,
    pub(super) h265: vk::VideoEncodeH265RateControlInfoKHR<'static>,
    pub(super) info: vk::VideoEncodeRateControlInfoKHR<'static>,
}

impl RateState {
    pub(super) fn new(encoder: &Encoder<'_>) -> Self {
        let plan = &encoder.plan;
        let [num, den] = plan.settings.frame_rate;
        let average = match plan.settings.rate_control {
            RateControl::ConstantQp(_) => 0,
            RateControl::Cbr(bitrate) | RateControl::Vbr(bitrate) => bitrate,
        };
        Self {
            hevc: plan.codec.is_hevc(),
            av1: plan.codec.is_av1(),
            av1_layer: ffi::RateControlLayerInfo::default(),
            av1_info: ffi::RateControlInfo::regular(plan.settings.gop),
            h264_layer: vk::VideoEncodeH264RateControlLayerInfoKHR::default(),
            h265_layer: vk::VideoEncodeH265RateControlLayerInfoKHR::default(),
            layer: vk::VideoEncodeRateControlLayerInfoKHR::default()
                .average_bitrate(average)
                .max_bitrate(plan.max_bitrate)
                .frame_rate_numerator(num)
                .frame_rate_denominator(den),
            h264: vk::VideoEncodeH264RateControlInfoKHR::default()
                .flags(
                    vk::VideoEncodeH264RateControlFlagsKHR::REGULAR_GOP
                        | vk::VideoEncodeH264RateControlFlagsKHR::REFERENCE_PATTERN_FLAT,
                )
                .gop_frame_count(plan.settings.gop)
                .idr_period(plan.settings.gop)
                .consecutive_b_frame_count(0)
                .temporal_layer_count(1),
            h265: vk::VideoEncodeH265RateControlInfoKHR::default()
                .flags(
                    vk::VideoEncodeH265RateControlFlagsKHR::REGULAR_GOP
                        | vk::VideoEncodeH265RateControlFlagsKHR::REFERENCE_PATTERN_FLAT,
                )
                .gop_frame_count(plan.settings.gop)
                .idr_period(plan.settings.gop)
                .consecutive_b_frame_count(0)
                .sub_layer_count(1),
            info: vk::VideoEncodeRateControlInfoKHR::default().rate_control_mode(
                vk::VideoEncodeRateControlModeFlagsKHR::from_raw(plan.settings.rate_control.mode()),
            ),
        }
    }

    /// Links the members and returns the first structure to chain: the rate control info,
    /// followed by the codec's for CBR and VBR (which extends the same structures), then `next`.
    pub(super) fn link(&mut self, next: *const std::ffi::c_void) -> *const std::ffi::c_void {
        let with_layer = self.layer.average_bitrate > 0;
        if with_layer {
            self.info.layer_count = 1;
            // Chained though Vulkan makes it optional: one driver fails the command buffer
            // without it (docs/observations/vulkan-h264-encode.md).
            self.info.p_layers = ptr::from_ref(&self.layer);
            self.info.virtual_buffer_size_in_ms = VIRTUAL_BUFFER_MS;
            self.info.initial_virtual_buffer_size_in_ms = INITIAL_VIRTUAL_BUFFER_MS;
            if self.hevc {
                self.layer.p_next = ptr::from_ref(&self.h265_layer).cast();
                self.h265.p_next = next;
                self.info.p_next = ptr::from_ref(&self.h265).cast();
            } else if self.av1 {
                self.layer.p_next = ptr::from_ref(&self.av1_layer).cast();
                self.av1_info.p_next = next;
                self.info.p_next = ptr::from_ref(&self.av1_info).cast();
            } else {
                self.layer.p_next = ptr::from_ref(&self.h264_layer).cast();
                self.h264.p_next = next;
                self.info.p_next = ptr::from_ref(&self.h264).cast();
            }
        } else {
            self.info.p_next = next;
        }
        ptr::from_ref(&self.info).cast()
    }
}
