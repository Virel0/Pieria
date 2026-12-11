//! One picture's composite: its data and new bitmaps written to its staging buffer, the copies
//! into the device buffers, and the dispatch on the output planes.

use ash::vk;

use super::{Buffer, MIN_BUFFER, Overlay, buffer, free};
use crate::decode::DecodeError;
use crate::picture::burn::{Bitmap, Packed};
use crate::vulkan::compute::{Plane, barrier};

type Stage = vk::PipelineStageFlags2;
type Access = vk::AccessFlags2;

/// A picture's composite, staged: the copies to record and the shader's work.
pub(crate) struct Staged {
    staging: vk::Buffer,
    /// Into the data buffer, then into the atlas.
    data: vk::BufferCopy,
    atlas: Vec<vk::BufferCopy>,
    push: [u32; 8],
    groups: [u32; 2],
}

impl Overlay {
    /// Writes `packed` (made from `bitmaps`) to staging buffer `slot`, made larger if need be.
    /// The device buffers must already hold it ([`Overlay::needs_room`]).
    ///
    /// # Safety
    ///
    /// No submission that reads staging buffer `slot` is pending.
    pub(crate) unsafe fn stage(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        slot: usize,
        packed: &Packed,
        bitmaps: &[Bitmap],
    ) -> Result<Staged, DecodeError> {
        if self.needs_room(packed) {
            return Err(DecodeError::Internal("an overlay's buffers too small"));
        }
        let data = packed.words.len() as u64 * 4;
        let mut need = data;
        for u in &packed.uploads {
            let b = bitmaps
                .get(u.bitmap)
                .ok_or(DecodeError::Internal("a bitmap gone"))?;
            need += b.pixels.len() as u64;
        }
        // SAFETY: as the caller promises.
        let target = unsafe { self.staging_for(device, memory, slot, need)? };
        let length = usize::try_from(need).map_err(|_| DecodeError::Internal("a large frame"))?;
        // SAFETY: the buffer's memory is host-visible and coherent, mapped whole for at least
        // `need` bytes while it lives; no submission reading it is pending (the caller's
        // promise), and nothing else refers to it.
        let out = unsafe { std::slice::from_raw_parts_mut(target.pointer, length) };
        let (head, mut rest) = out.split_at_mut(data as usize);
        for (to, word) in head.as_chunks_mut::<4>().0.iter_mut().zip(&packed.words) {
            to.copy_from_slice(&word.to_le_bytes());
        }
        let mut atlas = Vec::with_capacity(packed.uploads.len());
        let mut at = data;
        for u in &packed.uploads {
            let pixels = bitmaps
                .get(u.bitmap)
                .map(|b| &*b.pixels)
                .ok_or(DecodeError::Internal("a bitmap gone"))?;
            let (to, after) = rest.split_at_mut(pixels.len());
            to.copy_from_slice(pixels);
            rest = after;
            atlas.push(vk::BufferCopy {
                src_offset: at,
                dst_offset: u.at * 4,
                size: pixels.len() as u64,
            });
            at += pixels.len() as u64;
        }
        let tiles = packed.tiles;
        let [width, height] = self.plan.output.size;
        let [starts, entries] = packed.lists;
        let [x, y] = packed.first_tile;
        Ok(Staged {
            staging: target.buffer,
            data: vk::BufferCopy {
                src_offset: 0,
                dst_offset: 0,
                size: data,
            },
            atlas,
            push: [width, height, x, y, tiles[0], starts, entries, packed.count],
            groups: tiles,
        })
    }

    /// Staging buffer `slot`, made again if it holds less than `need` bytes.
    ///
    /// # Safety
    ///
    /// No submission that reads it is pending.
    unsafe fn staging_for(
        &mut self,
        device: &ash::Device,
        memory: &vk::PhysicalDeviceMemoryProperties,
        slot: usize,
        need: u64,
    ) -> Result<Buffer, DecodeError> {
        let current = self
            .staging
            .get_mut(slot)
            .ok_or(DecodeError::Internal("a staging slot past the overlay's"))?;
        if current.size >= need {
            return Ok(*current);
        }
        // SAFETY: not in use (the caller's promise).
        unsafe { free(device, current) };
        *current = Buffer::NONE;
        let size = need.next_power_of_two().max(MIN_BUFFER);
        *current = buffer(
            device,
            memory,
            size,
            vk::BufferUsageFlags::TRANSFER_SRC,
            true,
        )?;
        Ok(*current)
    }

    /// Records copying a staged picture's data and new bitmaps into the device buffers, after
    /// every earlier dispatch on the queue has read them.
    pub(crate) fn record_upload(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        staged: &Staged,
    ) {
        let buffers = [self.data.buffer, self.atlas.buffer];
        let before = buffers.map(|b| {
            buffer_barrier(
                b,
                (Stage::COMPUTE_SHADER, Access::NONE),
                (Stage::COPY, Access::TRANSFER_WRITE),
            )
        });
        let after = buffers.map(|b| {
            buffer_barrier(
                b,
                (Stage::COPY, Access::TRANSFER_WRITE),
                (Stage::COMPUTE_SHADER, Access::SHADER_STORAGE_READ),
            )
        });
        // SAFETY: recording on a queue whose family computes, so copies. The copies write
        // what the last pictures' dispatches read, so they wait for the compute stage of every
        // command before them on the queue (a write after a read needs no access made
        // available); afterwards the dispatch waits for the copies. Each region lies within
        // the staging buffer (written to `size` by `stage`) and within the device buffer it
        // goes to (`needs_room` was false when staged, and `make_room` only grows them), and
        // no region is empty.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().buffer_memory_barriers(&before),
            );
            device.cmd_copy_buffer(commands, staged.staging, self.data.buffer, &[staged.data]);
            let atlas: Vec<vk::BufferCopy> = staged
                .atlas
                .iter()
                .filter(|c| c.size > 0)
                .copied()
                .collect();
            if !atlas.is_empty() {
                device.cmd_copy_buffer(commands, staged.staging, self.atlas.buffer, &atlas);
            }
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().buffer_memory_barriers(&after),
            );
        }
    }

    /// Records the composite on `outputs` (the output planes, in GENERAL after the picture
    /// shader wrote them in this command buffer), after that shader's writes.
    pub(in crate::vulkan::compute) fn record_dispatch(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        staged: &Staged,
        outputs: &[Plane],
    ) {
        let both = Access::SHADER_STORAGE_READ | Access::SHADER_STORAGE_WRITE;
        let planes: Vec<_> = outputs
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (vk::ImageLayout::GENERAL, vk::ImageLayout::GENERAL),
                    (Stage::COMPUTE_SHADER, Access::SHADER_STORAGE_WRITE),
                    (Stage::COMPUTE_SHADER, both),
                )
            })
            .collect();
        let push: Vec<u8> = staged.push.iter().flat_map(|w| w.to_ne_bytes()).collect();
        let [x, y] = staged.groups;
        // SAFETY: recording on a compute queue. The barrier makes the picture shader's writes
        // to the output planes visible to this shader's reads and orders its writes after
        // them, the planes staying in GENERAL, the layout the set names. The pipeline, layout
        // and set are this overlay's, the set naming the device buffers (`make_room` ran before
        // any picture was staged); the push constants are the whole 32-byte range. The
        // workgroup counts are tiles of 16 samples of a picture at most 16,384 wide and high,
        // so at most 1,024 each.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&planes),
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[self.set],
                &[],
            );
            device.cmd_push_constants(
                commands,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &push,
            );
            device.cmd_dispatch(commands, x, y, 1);
        }
    }
}

/// A barrier on the whole of `buffer`, after `src` work and before `dst` work.
fn buffer_barrier(
    buffer: vk::Buffer,
    (src_stage, src_access): (Stage, Access),
    (dst_stage, dst_access): (Stage, Access),
) -> vk::BufferMemoryBarrier2<'static> {
    vk::BufferMemoryBarrier2::default()
        .src_stage_mask(src_stage)
        .src_access_mask(src_access)
        .dst_stage_mask(dst_stage)
        .dst_access_mask(dst_access)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .buffer(buffer)
        .offset(0)
        .size(vk::WHOLE_SIZE)
}
