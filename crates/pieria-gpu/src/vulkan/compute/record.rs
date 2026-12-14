//! Recording a [`Pipeline`]'s work: copying a picture into its input planes, running the
//! shader, and copying the output planes out (or, where the plan keeps pictures as they are and
//! nothing is burned in, the input planes, with no shader). Each step leaves the images in the
//! layout the next expects; the first starts from UNDEFINED, as each picture replaces the last.

use ash::vk;

use super::burn::{Overlay, Staged};
use super::{Pipeline, Plane, barrier, chroma_offset};
use crate::picture::Layout;

type Stage = vk::PipelineStageFlags2;
type Access = vk::AccessFlags2;
type ImageLayout = vk::ImageLayout;

/// Where a timestamp query pool's two queries go around the shader's work.
#[derive(Clone, Copy)]
pub(crate) struct Timestamps {
    pub(crate) pool: vk::QueryPool,
    pub(crate) first: u32,
}

/// A decoded picture to copy in: one layer of an NV12 or P010 image, in `layout`, cropped
/// from `offset` (even, as the decoders' crops are) to the plan's input size.
#[derive(Clone, Copy)]
pub(crate) struct Source {
    pub(crate) image: vk::Image,
    pub(crate) layer: u32,
    pub(crate) layout: vk::ImageLayout,
    pub(crate) offset: [u32; 2],
}

/// A dependency of the buffer barriers `b` alone.
fn mid<'a>(b: &'a [vk::BufferMemoryBarrier2<'a>]) -> vk::DependencyInfo<'a> {
    vk::DependencyInfo::default().buffer_memory_barriers(b)
}

/// The copies between a picture in a buffer (its luma plane at 0, its chroma plane at
/// [`chroma_offset`]) and the planes `planes`.
fn buffer_copies(layout: &Layout, planes: &[Plane]) -> Vec<vk::BufferImageCopy> {
    let offsets = [0, chroma_offset(layout)];
    planes
        .iter()
        .zip(offsets)
        .map(|(plane, offset)| {
            let [width, height] = plane.extent;
            vk::BufferImageCopy {
                buffer_offset: offset,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                },
                image_offset: vk::Offset3D::default(),
                image_extent: vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                },
            }
        })
        .collect()
}

impl Pipeline {
    fn inputs(&self) -> &[Plane] {
        self.planes.get(..2).unwrap_or(&[])
    }

    fn outputs(&self) -> &[Plane] {
        self.planes.get(2..).unwrap_or(&[])
    }

    /// The barriers that make the input planes ready to be copied into: from UNDEFINED, as the
    /// last picture's samples aren't needed, to TRANSFER_DST_OPTIMAL. The copy overwrites what
    /// the last picture's dispatch read, so it must wait for that dispatch's compute shader
    /// stage (a write after a read needs an execution dependency only, so no access is made
    /// available); with no stage at all, synchronization2 orders nothing before the barrier, and
    /// the copy and the layout change could run while the shader still reads the planes. Where
    /// the plan keeps pictures, the last picture may have been copied out of the input planes
    /// instead, so the copy waits for that copy's stage too.
    pub(super) fn inputs_to_copy(&self) -> Vec<vk::ImageMemoryBarrier2<'static>> {
        let last_read = if self.keeps() {
            Stage::COMPUTE_SHADER | Stage::COPY
        } else {
            Stage::COMPUTE_SHADER
        };
        self.inputs()
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (ImageLayout::UNDEFINED, ImageLayout::TRANSFER_DST_OPTIMAL),
                    (last_read, Access::NONE),
                    (Stage::COPY, Access::TRANSFER_WRITE),
                )
            })
            .collect()
    }

    /// Records copying a picture of the plan's input layout from `buffer` into the input
    /// planes. The buffer must hold [`super::padded_bytes`] of the input layout and allow
    /// transfer reads.
    pub(crate) fn record_upload(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        buffer: vk::Buffer,
    ) {
        let to_copy = self.inputs_to_copy();
        let copies = buffer_copies(&self.plan.input, self.inputs());
        // SAFETY: recording on a queue whose family copies (a compute or graphics family, or
        // one the caller checked). The images are this pipeline's, each moved from UNDEFINED
        // (the last picture's samples aren't needed) to the layout the copy names; each region
        // covers one whole plane from an offset in the buffer that is a multiple of 4, so of the
        // texel size, and the buffer holds the picture (the caller's promise).
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&to_copy),
            );
            for (plane, copy) in self.inputs().iter().zip(&copies) {
                device.cmd_copy_buffer_to_image(
                    commands,
                    buffer,
                    plane.image,
                    ImageLayout::TRANSFER_DST_OPTIMAL,
                    std::slice::from_ref(copy),
                );
            }
        }
    }

    /// The barriers around copying `source` in: the source's layer to TRANSFER_SRC_OPTIMAL and
    /// the input planes ready for the copy ([`Pipeline::inputs_to_copy`], after the last
    /// dispatch's reads) before; the source's layer back to its layout after.
    pub(super) fn picture_barriers(
        &self,
        source: &Source,
    ) -> (
        Vec<vk::ImageMemoryBarrier2<'static>>,
        [vk::ImageMemoryBarrier2<'static>; 1],
    ) {
        let range = vk::ImageSubresourceRange {
            base_array_layer: source.layer,
            ..super::colour_range()
        };
        let picture =
            |from, to, src: (Stage, Access), dst: (Stage, Access)| vk::ImageMemoryBarrier2 {
                subresource_range: range,
                ..barrier(source.image, (from, to), src, dst)
            };
        let mut before = vec![picture(
            source.layout,
            ImageLayout::TRANSFER_SRC_OPTIMAL,
            (Stage::ALL_COMMANDS, Access::NONE),
            (Stage::COPY, Access::TRANSFER_READ),
        )];
        before.extend(self.inputs_to_copy());
        let after = [picture(
            ImageLayout::TRANSFER_SRC_OPTIMAL,
            source.layout,
            (Stage::COPY, Access::NONE),
            (Stage::ALL_COMMANDS, Access::NONE),
        )];
        (before, after)
    }

    /// Records copying a decoded picture's two planes into the input planes. The source image
    /// must allow transfer reads, be shared with or owned by this queue's family, and hold the
    /// crop; it is left in its layout.
    pub(crate) fn record_from_picture(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        source: &Source,
    ) {
        let (before, after) = self.picture_barriers(source);
        let [x, y] = source.offset;
        let planes = [
            (vk::ImageAspectFlags::PLANE_0, [x, y]),
            (vk::ImageAspectFlags::PLANE_1, [x / 2, y / 2]),
        ];
        // SAFETY: recording on a compute queue, which copies parts of images. The source layer
        // is moved to TRANSFER_SRC_OPTIMAL and back, each submission on the queue waiting for the
        // one before; the input planes from UNDEFINED, their last contents unneeded. Each region
        // copies one plane of the source (an NV12 or P010 plane, whose formats are R8 or R16
        // with one or two components, compatible with the input planes' unsigned integer
        // formats of the same sizes) from the crop's offset, halved for chroma, to a whole input
        // plane, which lies inside the source as the crop does (the caller's promise).
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&before),
            );
            for ((aspect, [ox, oy]), plane) in planes.into_iter().zip(self.inputs()) {
                let [width, height] = plane.extent;
                let region = vk::ImageCopy {
                    src_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: aspect,
                        mip_level: 0,
                        base_array_layer: source.layer,
                        layer_count: 1,
                    },
                    src_offset: vk::Offset3D {
                        x: i32::try_from(ox).unwrap_or(0),
                        y: i32::try_from(oy).unwrap_or(0),
                        z: 0,
                    },
                    dst_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    dst_offset: vk::Offset3D::default(),
                    extent: vk::Extent3D {
                        width,
                        height,
                        depth: 1,
                    },
                };
                device.cmd_copy_image(
                    commands,
                    source.image,
                    ImageLayout::TRANSFER_SRC_OPTIMAL,
                    plane.image,
                    ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[region],
                );
            }
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&after),
            );
        }
    }

    /// The barriers before the first pass: the input planes, copied into in this command
    /// buffer, to GENERAL for the shader's sampled reads, and the output planes to GENERAL for
    /// its writes.
    fn planes_to_run(&self) -> Vec<vk::ImageMemoryBarrier2<'static>> {
        let mut before: Vec<_> = self
            .inputs()
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (ImageLayout::TRANSFER_DST_OPTIMAL, ImageLayout::GENERAL),
                    (Stage::COPY, Access::TRANSFER_WRITE),
                    (Stage::COMPUTE_SHADER, Access::SHADER_SAMPLED_READ),
                )
            })
            .collect();
        before.extend(self.outputs().iter().map(|p| {
            barrier(
                p.image,
                (ImageLayout::UNDEFINED, ImageLayout::GENERAL),
                (Stage::COPY, Access::NONE),
                (Stage::COMPUTE_SHADER, Access::SHADER_STORAGE_WRITE),
            )
        }));
        before
    }

    /// A barrier on the intermediate buffer between dispatches: after `src` (the stage is
    /// always the compute shader's) and before `dst`. Before a first pass it orders the write
    /// after the last second pass's reads, this picture's or an earlier one's (an execution
    /// dependency, as nothing read needs making visible); between the passes it makes the
    /// first pass's writes visible to the second's reads.
    pub(super) fn mid_barrier(
        &self,
        src: Access,
        dst: Access,
    ) -> [vk::BufferMemoryBarrier2<'static>; 1] {
        [vk::BufferMemoryBarrier2::default()
            .src_stage_mask(Stage::COMPUTE_SHADER)
            .src_access_mask(src)
            .dst_stage_mask(Stage::COMPUTE_SHADER)
            .dst_access_mask(dst)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(self.mid)
            .offset(0)
            .size(vk::WHOLE_SIZE)]
    }

    /// Records running the shader on the input planes, copied in, into the output planes:
    /// for each band, the first pass into the intermediate buffer and the second from it. Then
    /// the composite on them if `burn` gives one (its copies recorded before), with timestamps
    /// around all of it if `timestamps` names a pool. Where the picture skips the shader
    /// ([`Pipeline::copies`]), it only readies the input planes to be copied out.
    pub(crate) fn record_run(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        timestamps: Option<Timestamps>,
        burn: Option<(&Overlay, &Staged)>,
    ) {
        if self.copies(burn.is_some()) {
            self.record_kept(device, commands, timestamps);
            return;
        }
        let before = self.planes_to_run();
        let to_write = self.mid_barrier(Access::NONE, Access::SHADER_STORAGE_WRITE);
        let to_read = self.mid_barrier(Access::SHADER_STORAGE_WRITE, Access::SHADER_STORAGE_READ);
        let after: Vec<_> = self
            .outputs()
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (ImageLayout::GENERAL, ImageLayout::TRANSFER_SRC_OPTIMAL),
                    (Stage::COMPUTE_SHADER, Access::SHADER_STORAGE_WRITE),
                    (Stage::COPY, Access::TRANSFER_READ),
                )
            })
            .collect();
        // SAFETY: recording on a compute queue. The input planes were copied into in this
        // command buffer (record_upload or a copy from a picture), so they are in
        // TRANSFER_DST_OPTIMAL; the barriers make the copies visible to the shader's reads and
        // put every plane in GENERAL, the layout the descriptor set names. Each first pass's
        // writes to the intermediate buffer wait for every earlier second pass's reads, and each
        // second pass's reads for its first pass's writes. Both pipelines, their shared layout
        // and set are this pipeline's; each band's push constants are the range the layout
        // declares, written whole. The workgroup counts are at most 1,024 across and 6,144 down
        // (`picture::MAX_SIDE` rows, four a group), within every device's limit of 65,535. The
        // query pool, if any, holds timestamps at `first` and `first + 1` on a family with valid
        // timestamp bits (the caller's promise), reset here before they're written.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default()
                    .buffer_memory_barriers(&to_write)
                    .image_memory_barriers(&before),
            );
            if let Some(t) = timestamps {
                device.cmd_reset_query_pool(commands, t.pool, t.first, 2);
                device.cmd_write_timestamp2(commands, Stage::ALL_COMMANDS, t.pool, t.first);
            }
            device.cmd_bind_descriptor_sets(
                commands,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[self.set],
                &[],
            );
            for (i, band) in self.plan.passes.bands.iter().enumerate() {
                if i > 0 {
                    device.cmd_pipeline_barrier2(commands, &mid(&to_write));
                }
                let push = self.plan.band_push(band);
                let flags = vk::ShaderStageFlags::COMPUTE;
                device.cmd_push_constants(commands, self.layout, flags, 0, &push);
                let [x, y] = self.plan.across_groups(band);
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.across);
                device.cmd_dispatch(commands, x, y, 1);
                device.cmd_pipeline_barrier2(commands, &mid(&to_read));
                let [x, y] = self.plan.band_groups(band, self.tiling);
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, self.pipeline);
                device.cmd_dispatch(commands, x, y, 1);
            }
            if let Some((overlay, staged)) = burn {
                overlay.record_dispatch(device, commands, staged, self.outputs());
            }
            if let Some(t) = timestamps {
                device.cmd_write_timestamp2(commands, Stage::ALL_COMMANDS, t.pool, t.first + 1);
            }
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&after),
            );
        }
    }

    /// Records what [`Pipeline::record_run`] does for a picture that skips the shader: the
    /// input planes, copied into in this command buffer, made ready to be copied out
    /// (TRANSFER_SRC_OPTIMAL, after that copy's writes), with timestamps, if `timestamps` names a
    /// pool, around nothing, so the shader's time counts none for it.
    fn record_kept(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        timestamps: Option<Timestamps>,
    ) {
        let ready: Vec<_> = self
            .inputs()
            .iter()
            .map(|p| {
                barrier(
                    p.image,
                    (
                        ImageLayout::TRANSFER_DST_OPTIMAL,
                        ImageLayout::TRANSFER_SRC_OPTIMAL,
                    ),
                    (Stage::COPY, Access::TRANSFER_WRITE),
                    (Stage::COPY, Access::TRANSFER_READ),
                )
            })
            .collect();
        // SAFETY: recording on a compute queue. The input planes were copied into in this
        // command buffer, so they are in TRANSFER_DST_OPTIMAL; the barrier makes those writes
        // visible to the copy out. The query pool, if any, holds timestamps at `first` and
        // `first + 1` on a family with valid timestamp bits (the caller's promise), reset here
        // before they're written.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&ready),
            );
            if let Some(t) = timestamps {
                device.cmd_reset_query_pool(commands, t.pool, t.first, 2);
                device.cmd_write_timestamp2(commands, Stage::ALL_COMMANDS, t.pool, t.first);
                device.cmd_write_timestamp2(commands, Stage::ALL_COMMANDS, t.pool, t.first + 1);
            }
        }
    }

    /// Records copying the output planes, after [`Pipeline::record_run`], into `buffer`, which
    /// must hold [`super::padded_bytes`] of the output layout and allow transfer writes, and
    /// making the copy visible to the host. A picture that skipped the shader (`burned` says
    /// whether bitmaps were burned in, as `record_run` was told) is copied from the input
    /// planes, which hold it in the output layout.
    pub(crate) fn record_download(
        &self,
        device: &ash::Device,
        commands: vk::CommandBuffer,
        buffer: vk::Buffer,
        burned: bool,
    ) {
        let planes = if self.copies(burned) {
            self.inputs()
        } else {
            self.outputs()
        };
        let copies = buffer_copies(&self.plan.output, planes);
        let host = [vk::BufferMemoryBarrier2::default()
            .src_stage_mask(Stage::COPY)
            .src_access_mask(Access::TRANSFER_WRITE)
            .dst_stage_mask(Stage::HOST)
            .dst_access_mask(Access::HOST_READ)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(buffer)
            .offset(0)
            .size(vk::WHOLE_SIZE)];
        // SAFETY: the planes copied from are in TRANSFER_SRC_OPTIMAL after record_run's
        // barrier, and were made with TRANSFER_SRC usage (the input planes too, for this); the
        // input planes of a picture that skipped the shader have the output layout's sizes and
        // formats, as the plan keeps it. Each region covers one plane, at an offset that is a
        // multiple of 4 in a buffer holding the picture (the caller's promise); the barrier
        // makes the writes visible to the host once the submission is waited for.
        unsafe {
            for (plane, copy) in planes.iter().zip(&copies) {
                device.cmd_copy_image_to_buffer(
                    commands,
                    plane.image,
                    ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer,
                    std::slice::from_ref(copy),
                );
            }
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().buffer_memory_barriers(&host),
            );
        }
    }
}
