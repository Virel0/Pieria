//! Recording [`Dovi`]'s pass: its two dispatches between barriers, then the copy of its output
//! over the input planes.

use ash::vk;

use super::super::{Plane, barrier};
use super::Dovi;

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
        let [x, y] = self.groups;
        // SAFETY: recording on a compute queue. The input planes were copied into in this
        // command buffer, so they are in TRANSFER_DST_OPTIMAL; the first barrier makes that copy
        // visible to the first stage's sampled reads in GENERAL, the layout the set names. The
        // composed and output planes start from UNDEFINED after the last picture's reads and
        // copy. The barrier between the stages makes the composed planes' writes visible to
        // the second, which writes the output planes; the last barriers make those writes
        // visible to the copy and put the input planes back in TRANSFER_DST_OPTIMAL after the
        // first stage's reads. The set is this pass's; its parameter buffer `slot` was written
        // by the host before submission. The workgroup counts are at most 1,024 each way
        // (`picture::MAX_SIDE`, halved, over 8).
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
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.stages[0]);
            device.cmd_dispatch(commands, x, y, 1);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&between),
            );
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.stages[1]);
            device.cmd_dispatch(commands, x, y, 1);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&after),
            );
        }
        self.record_copy(device, commands);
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
