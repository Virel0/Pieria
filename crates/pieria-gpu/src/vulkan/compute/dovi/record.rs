//! Recording [`Dovi`]'s pass: its three stages between barriers, then the copy of its output
//! over the input planes.

use ash::vk;

use super::super::{Plane, barrier};
use super::{BAND_ROWS, CHUNK, Dovi, queue_header};

type Stage = vk::PipelineStageFlags2;
type Access = vk::AccessFlags2;
type ImageLayout = vk::ImageLayout;

impl Dovi {
    /// Records the pass on the input planes, just copied into (in TRANSFER_DST_OPTIMAL), with
    /// parameter buffer `slot`, and copies its output over them: they are left as a copy leaves
    /// them, which the picture shader's first barrier takes.
    pub(crate) fn record(&self, device: &ash::Device, commands: vk::CommandBuffer, slot: usize) {
        let Some(&set) = self.sets.get(slot) else {
            return;
        };
        let compute = Stage::COMPUTE_SHADER;
        let (read, write) = (Access::SHADER_STORAGE_READ, Access::SHADER_STORAGE_WRITE);
        let sampled = Access::SHADER_SAMPLED_READ;
        let general = ImageLayout::GENERAL;
        let mut before: Vec<_> = self
            .inputs
            .iter()
            .map(|p| {
                let layouts = (ImageLayout::TRANSFER_DST_OPTIMAL, general);
                barrier(
                    p.image,
                    layouts,
                    (Stage::COPY, Access::TRANSFER_WRITE),
                    (compute, sampled),
                )
            })
            .collect();
        // The last picture's reads of the composed planes and its copy out of the output
        // planes come before they are written again; their contents aren't needed.
        before.extend(self.composed.iter().map(|p| {
            barrier(
                p.image,
                (ImageLayout::UNDEFINED, general),
                (compute, read),
                (compute, write),
            )
        }));
        before.extend(self.output.iter().map(|p| {
            let src = (Stage::COPY, Access::TRANSFER_READ);
            barrier(
                p.image,
                (ImageLayout::UNDEFINED, general),
                src,
                (compute, write),
            )
        }));
        let between: Vec<_> = self
            .composed
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (general, general),
                    (compute, write),
                    (compute, read),
                )
            })
            .collect();
        let mut after: Vec<_> = self
            .output
            .iter()
            .map(|p| {
                let layouts = (general, ImageLayout::TRANSFER_SRC_OPTIMAL);
                barrier(
                    p.image,
                    layouts,
                    (compute, write),
                    (Stage::COPY, Access::TRANSFER_READ),
                )
            })
            .collect();
        after.extend(self.inputs.iter().map(|p| {
            let layouts = (general, ImageLayout::TRANSFER_DST_OPTIMAL);
            barrier(
                p.image,
                layouts,
                (compute, sampled),
                (Stage::COPY, Access::TRANSFER_WRITE),
            )
        }));
        // SAFETY: recording on a compute queue. The input planes were copied into in this
        // command buffer, so they are in TRANSFER_DST_OPTIMAL; the first barrier makes that copy
        // visible to the first stage's sampled reads in GENERAL, the layout the set names. The
        // composed and output planes start from UNDEFINED after the last picture's reads and
        // copy. The barrier between the stages makes the composed planes' writes visible to
        // the second, which writes the output planes; the last barriers make those writes
        // visible to the copy and put the input planes back in TRANSFER_DST_OPTIMAL after the
        // first stage's reads. The set is this pass's; its parameter buffer `slot` was written
        // by the host before submission. Each band's push constant is the range the layout
        // declares, written whole; its workgroup counts are at most 1,024 across
        // (`picture::MAX_SIDE`, halved, over 8) and 4 down.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&before),
            );
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[set],
                &[],
            );
            self.dispatch_bands(device, commands, self.stages[0]);
            self.record_queue_reset(device, commands);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&between),
            );
            self.dispatch_bands(device, commands, self.stages[1]);
            self.dispatch_queued(device, commands);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&after),
            );
        }
        self.record_copy(device, commands);
    }

    /// A barrier on the queue of steep conversions, whole.
    fn queue_barrier(
        &self,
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
            .buffer(self.queue.buffer)
            .offset(0)
            .size(vk::WHOLE_SIZE)
    }

    /// Records emptying the queue of steep conversions for this picture's second stage: after
    /// the last picture's third stage read it (its dispatches and its conversions), its header
    /// is set as `queue_header` gives it, and made visible to the second stage.
    ///
    /// # Safety
    ///
    /// Recording on a compute queue.
    unsafe fn record_queue_reset(&self, device: &ash::Device, commands: vk::CommandBuffer) {
        let compute = Stage::COMPUTE_SHADER;
        let read = Access::INDIRECT_COMMAND_READ | Access::SHADER_STORAGE_READ;
        let to_write = [self.queue_barrier(
            (Stage::DRAW_INDIRECT | compute, read),
            (Stage::ALL_TRANSFER, Access::TRANSFER_WRITE),
        )];
        let to_use = [self.queue_barrier(
            (Stage::ALL_TRANSFER, Access::TRANSFER_WRITE),
            (
                compute,
                Access::SHADER_STORAGE_READ | Access::SHADER_STORAGE_WRITE,
            ),
        )];
        let header = queue_header();
        // SAFETY: recording on a compute queue, which updates buffers. The queue was made with
        // TRANSFER_DST usage and holds its header, QUEUE_HEADER bytes (a multiple of 4, at most
        // the 65,536 an update takes) at offset 0; the barriers order the update after the last
        // picture's reads and before this one's second stage.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().buffer_memory_barriers(&to_write),
            );
            device.cmd_update_buffer(commands, self.queue.buffer, 0, &header);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().buffer_memory_barriers(&to_use),
            );
        }
    }

    /// Records the third stage after the second: a barrier making the second's writes to the
    /// queue visible to indirect reads and the shader, and ordering the output samples the third
    /// writes after the second's writes; then one indirect dispatch for each chunk of the queue,
    /// from the dispatch the second stage counted for it (none where it queued nothing there).
    ///
    /// # Safety
    ///
    /// Recording on a compute queue, with this pass's set bound, after the second stage.
    unsafe fn dispatch_queued(&self, device: &ash::Device, commands: vk::CommandBuffer) {
        let compute = Stage::COMPUTE_SHADER;
        let write = Access::SHADER_STORAGE_WRITE;
        let general = ImageLayout::GENERAL;
        let queued = [self.queue_barrier(
            (compute, write),
            (
                Stage::DRAW_INDIRECT | compute,
                Access::INDIRECT_COMMAND_READ | Access::SHADER_STORAGE_READ,
            ),
        )];
        let outputs: Vec<_> = self
            .output
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (general, general),
                    (compute, write),
                    (compute, write),
                )
            })
            .collect();
        // SAFETY: as the caller promises; the barrier names the queue and this pass's output
        // planes, in GENERAL since the first barrier of `record`. The pipeline is this pass's,
        // of its layout, whose push constant range is the 4 bytes written. The queue was made
        // with INDIRECT_BUFFER usage and each chunk's dispatch sits at 16 + 16k, a multiple of
        // 4, inside its header; the second stage counts at most CHUNK / 64 workgroups for one,
        // within every device's limit of 65,535.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default()
                    .buffer_memory_barriers(&queued)
                    .image_memory_barriers(&outputs),
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.stages[2]);
            for k in 0..self.chunks {
                let first = k.saturating_mul(CHUNK as u32);
                let flags = vk::ShaderStageFlags::COMPUTE;
                device.cmd_push_constants(commands, self.layout, flags, 0, &first.to_ne_bytes());
                let offset = 16 + 16 * u64::from(k);
                device.cmd_dispatch_indirect(commands, self.queue.buffer, offset);
            }
            // Tests read the count back (`Dovi::steep`), so make the second stage's writes
            // available to the host once the submission is waited for.
            #[cfg(test)]
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().buffer_memory_barriers(&[
                    self.queue_barrier((compute, write), (Stage::HOST, Access::HOST_READ))
                ]),
            );
        }
    }

    /// Records `stage` over the picture, a band of [`BAND_ROWS`] chroma rows at a time.
    ///
    /// # Safety
    ///
    /// Recording on a compute queue, with this pass's set bound.
    unsafe fn dispatch_bands(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        stage: vk::Pipeline,
    ) {
        // SAFETY: as the caller promises; the pipeline is this pass's, of its layout, whose
        // push constant range is the 4 bytes written; at most 4 workgroups down per band.
        unsafe {
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, stage);
            for first in (0..self.rows).step_by(BAND_ROWS as usize) {
                let flags = vk::ShaderStageFlags::COMPUTE;
                device.cmd_push_constants(commands, self.layout, flags, 0, &first.to_ne_bytes());
                let down = (self.rows - first).min(BAND_ROWS).div_ceil(super::GROUP);
                device.cmd_dispatch(commands, self.groups, down, 1);
            }
        }
    }

    /// Records copying the output planes over the input planes, each whole.
    fn record_copy(&self, device: &ash::Device, commands: vk::CommandBuffer) {
        let layers = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        };
        for (from, to) in self.output.iter().zip(&self.inputs) {
            let [width, height] = from.extent;
            let region = vk::ImageCopy {
                src_subresource: layers,
                src_offset: vk::Offset3D::default(),
                dst_subresource: layers,
                dst_offset: vk::Offset3D::default(),
                extent: vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                },
            };
            copy(device, commands, from, to, region);
        }
    }
}

/// One whole-plane copy between images of the same format and size.
fn copy(
    device: &ash::Device,
    commands: vk::CommandBuffer,
    from: &Plane,
    to: &Plane,
    region: vk::ImageCopy,
) {
    // SAFETY: recording on a compute queue, which copies images. The output plane (made with
    // TRANSFER_SRC usage) is in TRANSFER_SRC_OPTIMAL and the input plane (TRANSFER_DST usage) in
    // TRANSFER_DST_OPTIMAL, as the barriers before left them; both have the same format and
    // size, so the region, the whole plane, lies inside each.
    unsafe {
        device.cmd_copy_image(
            commands,
            from.image,
            ImageLayout::TRANSFER_SRC_OPTIMAL,
            to.image,
            ImageLayout::TRANSFER_DST_OPTIMAL,
            &[region],
        );
    }
}
