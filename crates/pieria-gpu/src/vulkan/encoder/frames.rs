//! Encoding pictures: each goes through one of a few slots, so the next pictures are read and
//! copied in while earlier ones encode. A slot holds a mapped staging buffer the picture is
//! written to, the source image it's copied into on the transfer queue, the mapped buffer the
//! encoder writes its bitstream to, two command buffers, the semaphore that makes the encode
//! wait for the copy, the fence that says the encode is done, and the structures that encode
//! names, kept until then. One query per slot reports where the bitstream is and whether the
//! picture was encoded.

mod coding;
mod headers;
mod headers_av1;
mod headers_h265;
mod record;

use std::ptr;
use std::time::Duration;

use ash::vk;

use super::memory::Mapped;
use super::session::check;
use super::{Encoder, Owned};
use crate::encode::{
    Codec, EncodeError, FEEDBACK_NEEDED, Segment, SegmentStats, pad_nv12, pad_p010, picture,
};

/// Pictures in flight at once: enough for reading, copying and encoding to overlap.
const IN_FLIGHT: u32 = 4;

/// How long Pieria waits for one picture before deciding the GPU has stopped.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(20);

/// `VK_QUERY_RESULT_STATUS_COMPLETE_KHR`.
const STATUS_COMPLETE: i64 = 1;

/// One picture's resources.
pub(super) struct Slot {
    staging: Mapped,
    source: vk::Image,
    source_view: vk::ImageView,
    bitstream: Mapped,
    transfer_commands: vk::CommandBuffer,
    encode_commands: vk::CommandBuffer,
    copied: vk::Semaphore,
    encoded: vk::Fence,
    /// Whether a picture is being encoded in it.
    busy: bool,
    /// The structures its last encode names, kept until that encode is done
    /// ([`coding::Recorded`]).
    recorded: Option<Box<coding::Recorded>>,
}

/// Writes an NV12 `input` of `size` into `slot`'s staging buffer, padded to `coded`: as
/// [`fill_slot_as`] for H.264.
#[cfg(test)]
fn fill_slot(
    slot: &Slot,
    input: &[u8],
    size: [u32; 2],
    coded: [u32; 2],
) -> Result<(), EncodeError> {
    fill_slot_as(slot, Codec::H264, input, size, coded)
}

/// Writes an NV12 (or for `codec`'s 10 bits, P010) `input` of `size` into `slot`'s staging
/// buffer, padded to `coded`, or refuses if the slot's last picture is still being encoded, as
/// the GPU may still read the buffer.
fn fill_slot_as(
    slot: &Slot,
    codec: Codec,
    input: &[u8],
    size: [u32; 2],
    coded: [u32; 2],
) -> Result<(), EncodeError> {
    if slot.busy {
        return Err(EncodeError::Output("a slot filled while still encoding"));
    }
    let length = usize::try_from(slot.staging.size).unwrap_or(0);
    // SAFETY: the staging buffer's memory is host-visible and coherent, mapped from offset 0 for
    // at least `length` bytes (its requirements were checked to be no smaller), and stays mapped
    // while the encoder lives. The slot isn't busy (checked above), so no submitted command reads
    // it, and no other reference to it exists.
    let staging = unsafe { std::slice::from_raw_parts_mut(slot.staging.pointer, length) };
    if codec.ten_bit() {
        pad_p010(input, size, coded, staging);
    } else {
        pad_nv12(input, size, coded, staging);
    }
    Ok(())
}

impl Encoder<'_> {
    /// Creates the DPB image, the query pool, the command pools and every slot.
    pub(super) fn create_frames(&mut self) -> Result<(), EncodeError> {
        let dpb = self.image(2, vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR, false)?;
        self.dpb = dpb;
        self.dpb_views = [self.view(dpb, 0)?, self.view(dpb, 1)?];
        self.create_query_pool()?;
        let transfer = self.command_buffers(self.queues.transfer_family)?;
        let encode = self.command_buffers(self.queues.encode_family)?;
        let [width, height] = self.plan.coded_extent;
        let picture_bytes = self.plan.codec.picture_bytes(width, height);
        for (transfer_commands, encode_commands) in transfer.into_iter().zip(encode) {
            let staging =
                self.mapped_buffer(picture_bytes, vk::BufferUsageFlags::TRANSFER_SRC, false)?;
            let usage =
                vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR | vk::ImageUsageFlags::TRANSFER_DST;
            let source = self.image(1, usage, true)?;
            let source_view = self.view(source, 0)?;
            let bitstream = self.mapped_buffer(
                self.plan.bitstream_capacity,
                vk::BufferUsageFlags::VIDEO_ENCODE_DST_KHR,
                true,
            )?;
            // SAFETY: default create infos with their sType set; no allocator.
            let copied = unsafe {
                self.device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            }
            .map_err(|e| EncodeError::Vulkan("vkCreateSemaphore", e.as_raw()))?;
            self.own(Owned::Semaphore(copied));
            // SAFETY: as above.
            let encoded = unsafe {
                self.device
                    .create_fence(&vk::FenceCreateInfo::default(), None)
            }
            .map_err(|e| EncodeError::Vulkan("vkCreateFence", e.as_raw()))?;
            self.own(Owned::Fence(encoded));
            self.slots.push(Slot {
                staging,
                source,
                source_view,
                bitstream,
                transfer_commands,
                encode_commands,
                copied,
                encoded,
                busy: false,
                recorded: None,
            });
        }
        Ok(())
    }

    fn create_query_pool(&mut self) -> Result<(), EncodeError> {
        let device = &self.device;
        let pool = self.profile.with(|profile, _| {
            let feedback = vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR {
                p_next: ptr::from_ref(profile).cast(),
                encode_feedback_flags: vk::VideoEncodeFeedbackFlagsKHR::from_raw(FEEDBACK_NEEDED),
                ..Default::default()
            };
            let info = vk::QueryPoolCreateInfo {
                p_next: ptr::from_ref(&feedback).cast(),
                query_type: vk::QueryType::VIDEO_ENCODE_FEEDBACK_KHR,
                query_count: IN_FLIGHT,
                ..Default::default()
            };
            // SAFETY: an encode feedback pool chains the encoder's encode profile
            // (VUID-VkQueryPoolCreateInfo-queryType-07133) and asks only for feedback the
            // driver supports (the plan checked FEEDBACK_NEEDED against it). No allocator.
            unsafe { device.create_query_pool(&info, None) }
        });
        let pool = pool.map_err(|e| EncodeError::Vulkan("vkCreateQueryPool", e.as_raw()))?;
        self.query_pool = pool;
        self.own(Owned::QueryPool(pool));
        Ok(())
    }

    /// A command pool on `family` and [`IN_FLIGHT`] command buffers from it.
    fn command_buffers(&mut self, family: u32) -> Result<Vec<vk::CommandBuffer>, EncodeError> {
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(family);
        // SAFETY: a family the device was created with; no allocator.
        let pool = unsafe { self.device.create_command_pool(&info, None) }
            .map_err(|e| EncodeError::Vulkan("vkCreateCommandPool", e.as_raw()))?;
        self.own(Owned::CommandPool(pool));
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(IN_FLIGHT);
        // SAFETY: a pool of this device; the buffers are freed with it.
        unsafe { self.device.allocate_command_buffers(&info) }
            .map_err(|e| EncodeError::Vulkan("vkAllocateCommandBuffers", e.as_raw()))
    }

    /// Encodes one segment: pictures from `next` until it has given `gop` of them or says
    /// there are no more, written to `out` as Annex B starting with the parameter sets, or for
    /// AV1 as temporal units of OBUs starting with the sequence header. `next` fills a picture
    /// of the planned size as NV12, or P010 for 10 bits (the luma plane,
    /// then the chroma plane with Cb and Cr interleaved) and returns whether it did. After a failure the encoder refuses
    /// any further segment.
    pub(crate) fn encode_segment(
        &mut self,
        next: &mut dyn FnMut(&mut [u8]) -> std::io::Result<bool>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        if self.broken {
            return Err(EncodeError::Output("the encoder failed earlier"));
        }
        let result = self.segment(next, out);
        if result.is_err() {
            self.broken = true;
            // Unbounded: Vulkan has no wait for idle with a time limit. A picture that missed
            // PICTURE_TIMEOUT has already failed the segment; if the GPU never finishes it, this
            // waits until the driver gives up and reports the device lost.
            // SAFETY: a valid device; waiting has no other rule. Its failure leaves nothing
            // running either.
            let _ = unsafe { self.device.device_wait_idle() };
        }
        result
    }

    fn segment(
        &mut self,
        next: &mut dyn FnMut(&mut [u8]) -> std::io::Result<bool>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        let header = self.header.clone();
        let mut segment = if self.plan.codec.is_av1() {
            let size = self.plan.picture_extent();
            Segment::av1(out, &header, size, &pieria_core::Limits::default())
        } else {
            Segment::for_codec(self.plan.codec, out, &header)
        };
        let settings = self.plan.settings;
        let bytes = self
            .plan
            .codec
            .picture_bytes(settings.width, settings.height);
        let mut input = vec![0u8; usize::try_from(bytes).unwrap_or(0)];
        let slots = self.slots.len();
        let mut position = 0u32;
        while position < settings.gop {
            let k = position as usize % slots;
            self.collect(k, &mut segment)?;
            if !next(&mut input).map_err(|e| EncodeError::Input(e.kind()))? {
                break;
            }
            self.fill(k, &input)?;
            let mut picture = picture(position, self.segments, self.plan.log2_max_frame_num);
            if let Some(tools) = self.plan.av1.filter(|_| self.plan.codec.is_av1()) {
                // AV1 reads the key frame's slot from every inter frame (`av1::frame`).
                let f = crate::encode::av1::frame(position, tools.caps.single_reference_name_mask);
                picture.setup_slot = f.setup_slot;
                picture.reference_slot = f.reference_slot;
            }
            self.submit(k, position, &picture)?;
            position += 1;
        }
        for i in 0..slots {
            self.collect((position as usize + i) % slots, &mut segment)?;
        }
        if position > 0 {
            self.segments += 1;
        }
        Ok(SegmentStats {
            pictures: segment.pictures(),
            bytes: segment.bytes(),
        })
    }

    /// Writes `input` into slot `k`'s staging buffer, padded to the coded size.
    fn fill(&mut self, k: usize, input: &[u8]) -> Result<(), EncodeError> {
        let slot = self
            .slots
            .get(k)
            .ok_or(EncodeError::Output("no such slot"))?;
        let settings = &self.plan.settings;
        fill_slot_as(
            slot,
            self.plan.codec,
            input,
            [settings.width, settings.height],
            self.plan.coded_extent,
        )
    }

    /// Waits for slot `k`'s picture, if it has one, and writes its bitstream to `segment`.
    fn collect(&mut self, k: usize, segment: &mut Segment<'_>) -> Result<(), EncodeError> {
        let Some(slot) = self.slots.get_mut(k).filter(|s| s.busy) else {
            return Ok(());
        };
        slot.busy = false;
        let fences = [slot.encoded];
        let timeout = u64::try_from(PICTURE_TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        // SAFETY: a fence of this device that a submission will signal.
        unsafe { self.device.wait_for_fences(&fences, true, timeout) }
            .map_err(|e| EncodeError::Vulkan("vkWaitForFences", e.as_raw()))?;
        // 32-bit results: one driver wrote the two values as 32 bits each even when asked for
        // 64 (docs/observations/vulkan-h264-encode.md), and a bitstream never needs more.
        let mut results = [0u32; 3];
        let get = self.device.fp_v1_0().get_query_pool_results;
        let flags = vk::QueryResultFlags::WAIT | vk::QueryResultFlags::WITH_STATUS_KHR;
        // SAFETY: query `k` of this pool was reset, begun and ended in the submission just
        // waited for. With 32-bit results and status, an encode feedback query asking for two
        // values writes three u32: the values in flag order, then the status, which is what
        // `results` holds and the stride gives.
        let result = unsafe {
            get(
                self.device.handle(),
                self.query_pool,
                u32::try_from(k).unwrap_or(0),
                1,
                size_of_val(&results),
                results.as_mut_ptr().cast(),
                size_of_val(&results) as u64,
                flags,
            )
        };
        check(result, "vkGetQueryPoolResults")?;
        let [offset, bytes, status] = results;
        let (offset, bytes) = (u64::from(offset), u64::from(bytes));
        let status = i64::from(status as i32);
        if status != STATUS_COMPLETE {
            return Err(EncodeError::Status(status));
        }
        let end = offset.saturating_add(bytes);
        if bytes == 0 || end > slot.bitstream.size {
            return Err(EncodeError::Output("a bitstream outside its buffer"));
        }
        // SAFETY: the bitstream buffer's memory is host-visible and coherent, mapped from offset
        // 0 for at least its size, which `offset + bytes` doesn't pass. The encode that wrote
        // it finished (its fence was waited for) and a barrier made its writes visible to the
        // host; nothing writes the slot again until it's submitted again.
        let data = unsafe {
            std::slice::from_raw_parts(slot.bitstream.pointer.add(offset as usize), bytes as usize)
        };
        segment.picture(data)
    }
}

#[cfg(test)]
mod tests;
