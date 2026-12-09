//! The commands themselves: a picture's video coding scope (binding the session, its
//! parameters and the DPB pictures, and the decode), and a picture's copy out of its image into
//! a buffer the host reads.
//!
//! Every structure a decode names is kept in a [`Recorded`] until the GPU is done with the
//! command buffer: NVIDIA's driver (580) read them after `vkCmdDecodeVideoKHR` returned, and
//! decoded B pictures wrongly, or crashed in `vkEndCommandBuffer`, when they were gone by then
//! (docs/observations/vulkan-h264-decode.md).

use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

use super::Session;
use crate::decode::{Format, Job, ReferenceInfo};

/// The bits of a flags structure with every flag clear.
fn clear<const N: usize>() -> std_video::__BindgenBitfieldUnit<[u8; N]> {
    std_video::__BindgenBitfieldUnit::new([0; N])
}

/// The `FrameNum` a reference is described with, for a picture whose `frame_num` is `current`:
/// a short-term reference's FrameNumWrap (8.2.4.1) plus MaxFrameNum, which is its `FrameNum`
/// where that is above `current`, and its `FrameNum` plus MaxFrameNum elsewhere. NVIDIA's driver
/// (580) ordered P slices' initial lists by the `FrameNum` it was given, without wrapping it
/// past MaxFrameNum, so once `frame_num` wrapped the lists came out in the wrong order; these
/// numbers order them right, and wrapping them as 8.2.4.1 does gives each reference's
/// FrameNumWrap again (docs/observations/vulkan-h264-decode.md). A long-term reference keeps its
/// `LongTermFrameIdx`, and where MaxFrameNum is 65,536 the number wouldn't fit 16 bits, so it
/// stays `FrameNum`.
pub(super) fn std_frame_num(info: &ReferenceInfo, current: u16, max_frame_num: u32) -> u16 {
    if info.long_term || info.frame_num > current {
        return info.frame_num;
    }
    u16::try_from(u32::from(info.frame_num) + max_frame_num).unwrap_or(info.frame_num)
}

/// A stored frame as `StdVideoDecodeH264ReferenceInfo` describes it, with `frame_num` as its
/// `FrameNum`: both field flags clear, which names a frame. A frame inferred for a gap is
/// described as one, unless `filled`: then its slot holds the last reference picture before the
/// gap ([`Session::conceal`]), and it is described as that picture, as ffmpeg's decoder treats
/// such frames (docs/observations/vulkan-h264-decode.md).
fn std_reference(
    info: &ReferenceInfo,
    frame_num: u16,
    filled: bool,
) -> std_video::StdVideoDecodeH264ReferenceInfo {
    let mut flags = std_video::StdVideoDecodeH264ReferenceInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_used_for_long_term_reference(u32::from(info.long_term));
    flags.set_is_non_existing(u32::from(info.non_existing && !filled));
    std_video::StdVideoDecodeH264ReferenceInfo {
        flags,
        FrameNum: frame_num,
        reserved: 0,
        PicOrderCnt: info.order,
    }
}

/// The picture being decoded as `StdVideoDecodeH264PictureInfo` describes it: a frame.
fn std_picture(job: &Job) -> std_video::StdVideoDecodeH264PictureInfo {
    let p = &job.picture;
    let mut flags = std_video::StdVideoDecodeH264PictureInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_is_intra(u32::from(p.intra));
    flags.set_IdrPicFlag(u32::from(p.idr));
    flags.set_is_reference(u32::from(p.reference));
    std_video::StdVideoDecodeH264PictureInfo {
        flags,
        seq_parameter_set_id: p.sps_id,
        pic_parameter_set_id: p.pps_id,
        reserved1: 0,
        reserved2: 0,
        frame_num: p.frame_num,
        idr_pic_id: p.idr_pic_id,
        PicOrderCnt: p.order,
    }
}

/// Every structure one decode names, each at an address that doesn't move: in a box, or in a
/// vector filled before any pointer to it is taken and never changed after. The pointers
/// between them are raw, so the `'static` lifetimes claim nothing; the box is kept until the
/// GPU is done with the command buffer that names them.
pub(super) struct Recorded {
    std_picture: std_video::StdVideoDecodeH264PictureInfo,
    slice_offsets: Vec<u32>,
    /// The picture to decode into's slot, then each reference's.
    std_slots: Vec<std_video::StdVideoDecodeH264ReferenceInfo>,
    resources: Vec<vk::VideoPictureResourceInfoKHR<'static>>,
    dpb_infos: Vec<vk::VideoDecodeH264DpbSlotInfoKHR<'static>>,
    slots: Vec<vk::VideoReferenceSlotInfoKHR<'static>>,
    /// What the coding scope binds: each reference in its slot, then the picture to decode
    /// into, without one (-1).
    bound: Vec<vk::VideoReferenceSlotInfoKHR<'static>>,
    picture_info: vk::VideoDecodeH264PictureInfoKHR<'static>,
    begin: vk::VideoBeginCodingInfoKHR<'static>,
    decode: vk::VideoDecodeInfoKHR<'static>,
}

impl Session {
    /// The picture in layer `slot` of the DPB image, or of the image decoded into when they
    /// are distinct, at the coded size of `format`.
    fn resource(
        &self,
        slot: u8,
        format: &Format,
        decoded: bool,
    ) -> vk::VideoPictureResourceInfoKHR<'static> {
        let views = match (&self.output, decoded) {
            (Some((_, views)), true) => views,
            _ => &self.dpb_views,
        };
        let [width, height] = format.coded_extent;
        vk::VideoPictureResourceInfoKHR {
            coded_extent: vk::Extent2D { width, height },
            image_view_binding: views.get(usize::from(slot)).copied().unwrap_or_default(),
            ..Default::default()
        }
    }

    /// The structures that decode `job` from `range` bytes of `source`.
    fn recorded(&self, job: &Job, source: vk::Buffer, range: u64) -> Box<Recorded> {
        let format = &job.format;
        let max_frame_num = 1u32 << (u32::from(job.sps.log2_max_frame_num_minus4) + 4);
        let current = job.picture.frame_num;
        let setup = std_reference(&job.setup, job.setup.frame_num, self.caps.conceal);
        let references = job.references.iter().map(|r| {
            let frame_num = std_frame_num(&r.info, current, max_frame_num);
            std_reference(&r.info, frame_num, self.caps.conceal)
        });
        let slots: Vec<u8> = std::iter::once(job.slot)
            .chain(job.references.iter().map(|r| r.slot))
            .collect();
        let mut r = Box::new(Recorded {
            std_picture: std_picture(job),
            slice_offsets: job.slice_offsets.clone(),
            std_slots: std::iter::once(setup).chain(references).collect(),
            resources: slots
                .iter()
                .map(|&slot| self.resource(slot, format, false))
                .collect(),
            dpb_infos: Vec::new(),
            slots: Vec::new(),
            bound: Vec::new(),
            picture_info: vk::VideoDecodeH264PictureInfoKHR::default(),
            begin: vk::VideoBeginCodingInfoKHR::default(),
            decode: vk::VideoDecodeInfoKHR::default(),
        });
        r.dpb_infos = r
            .std_slots
            .iter()
            .map(|s| vk::VideoDecodeH264DpbSlotInfoKHR {
                p_std_reference_info: s,
                ..Default::default()
            })
            .collect();
        r.slots = r
            .resources
            .iter()
            .zip(&r.dpb_infos)
            .zip(&slots)
            .map(|((resource, dpb), &slot)| vk::VideoReferenceSlotInfoKHR {
                p_next: ptr::from_ref(dpb).cast(),
                slot_index: i32::from(slot),
                p_picture_resource: resource,
                ..Default::default()
            })
            .collect();
        // The references, then the picture to decode into, which isn't in its slot yet.
        let mut bound: Vec<_> = r
            .slots
            .iter()
            .skip(1)
            .map(|s| vk::VideoReferenceSlotInfoKHR {
                p_next: ptr::null(),
                ..*s
            })
            .collect();
        bound.extend(
            r.resources
                .first()
                .map(|resource| vk::VideoReferenceSlotInfoKHR {
                    slot_index: -1,
                    p_picture_resource: resource,
                    ..Default::default()
                }),
        );
        r.bound = bound;
        r.picture_info = vk::VideoDecodeH264PictureInfoKHR {
            p_std_picture_info: &r.std_picture,
            slice_count: u32::try_from(r.slice_offsets.len()).unwrap_or(0),
            p_slice_offsets: r.slice_offsets.as_ptr(),
            ..Default::default()
        };
        r.begin = vk::VideoBeginCodingInfoKHR {
            video_session: self.session,
            video_session_parameters: self.parameters.handle,
            reference_slot_count: u32::try_from(r.bound.len()).unwrap_or(0),
            p_reference_slots: r.bound.as_ptr(),
            ..Default::default()
        };
        let references = r.slots.get(1..).unwrap_or(&[]);
        r.decode = vk::VideoDecodeInfoKHR {
            p_next: ptr::from_ref(&r.picture_info).cast(),
            src_buffer: source,
            src_buffer_offset: 0,
            src_buffer_range: range,
            dst_picture_resource: self.resource(job.slot, format, true),
            p_setup_reference_slot: r.slots.first().map_or(ptr::null(), ptr::from_ref),
            reference_slot_count: u32::try_from(references.len()).unwrap_or(0),
            p_reference_slots: references.as_ptr(),
            ..Default::default()
        };
        r
    }
}

/// Records the video coding scope that decodes `job` from `range` bytes of `source`, and gives
/// the structures it names, to keep until the GPU is done with `buffer`.
pub(super) fn record(
    session: &Session,
    buffer: vk::CommandBuffer,
    job: &Job,
    source: vk::Buffer,
    range: u64,
) -> Box<Recorded> {
    let r = session.recorded(job, source, range);
    let f = session.video.fp();
    // SAFETY: `buffer` is recording on the decode family, which supports H.264 decoding, as the
    // session was created for (VUID-vkCmdBeginVideoCodingKHR-commandBuffer-07231), outside any
    // coding scope. The parameters belong to the session and hold the picture's SPS and PPS.
    // The bound pictures are distinct layers of the DPB image, in the DPB layout, no larger
    // than the session's size; each reference is bound to the slot the stream's buffer keeps
    // it in, distinct slots below the session's count, no more than its active references;
    // the picture to decode into is bound without a slot (-1). Every structure is in `r`, which
    // the caller keeps until the GPU is done with the command buffer.
    unsafe { (f.cmd_begin_video_coding_khr)(buffer, &r.begin) };
    if !session.started {
        let control =
            vk::VideoCodingControlInfoKHR::default().flags(vk::VideoCodingControlFlagsKHR::RESET);
        // SAFETY: inside the session's first coding scope, as a reset must be
        // (VUID-vkCmdControlVideoCodingKHR-flags-07017).
        unsafe { (f.cmd_control_video_coding_khr)(buffer, &control) };
    }
    let decode = session.decode.fp().cmd_decode_video_khr;
    // SAFETY: inside the coding scope. The source is a decode source buffer for the profile,
    // the range from offset 0 (aligned) a multiple of the driver's size alignment within the
    // buffer, holding the picture's slices, each at an offset below the range, after a start
    // code. The output is the slot's DPB picture (the same as the setup picture where they
    // coincide, in the DPB layout) or its layer of the picture decoded into (in the decode
    // output layout). The setup slot names the picture bound without a slot; each reference
    // the slot it was bound with; each chains H.264's DPB slot information, and the decode
    // chains the H.264 picture information. Every structure is in `r`, kept as above.
    unsafe { decode(buffer, &r.decode) };
    let end = vk::VideoEndCodingInfoKHR::default();
    // SAFETY: inside the coding scope begun above.
    unsafe { (f.cmd_end_video_coding_khr)(buffer, &end) };
    r
}

/// Records the copy of the picture in `slot`, cropped as `format` says, into readback buffer
/// number `readback`: NV12, the luma plane then the chroma plane, with no padding.
pub(super) fn record_copy(
    session: &Session,
    buffer: vk::CommandBuffer,
    slot: u8,
    readback: usize,
    format: &Format,
) {
    let (image, layout) = match &session.output {
        Some((image, _)) => (*image, vk::ImageLayout::VIDEO_DECODE_DST_KHR),
        None => (session.dpb, vk::ImageLayout::VIDEO_DECODE_DPB_KHR),
    };
    let Some(target) = session.readbacks.get(readback) else {
        return;
    };
    let layer = u32::from(slot);
    let barrier = |from, to, src, dst, access| {
        vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src)
            .dst_stage_mask(dst)
            .dst_access_mask(access)
            .old_layout(from)
            .new_layout(to)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(super::record::layer_range(layer, 1))
    };
    let before = [barrier(
        layout,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        vk::PipelineStageFlags2::ALL_COMMANDS,
        vk::PipelineStageFlags2::COPY,
        vk::AccessFlags2::TRANSFER_READ,
    )];
    let after = [barrier(
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        layout,
        vk::PipelineStageFlags2::COPY,
        vk::PipelineStageFlags2::ALL_COMMANDS,
        vk::AccessFlags2::NONE,
    )];
    let host = [vk::BufferMemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::COPY)
        .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::HOST)
        .dst_access_mask(vk::AccessFlags2::HOST_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .buffer(target.buffer)
        .offset(0)
        .size(vk::WHOLE_SIZE)];
    let regions = copy_regions(format, layer);
    let d = &session.device;
    // SAFETY: recording on the copy queue, whose family copies parts of images (its transfer
    // granularity is 1x1x1, or it is a graphics or compute family) and supports the stages and
    // accesses named; ALL_COMMANDS is valid on any queue. The image is this device's, the
    // layer the slot's, in `layout` between submissions (each submission waits for the one
    // before through the timeline semaphore, which orders the layout changes), and shared
    // concurrently or owned by this family. The regions lie inside the layer: the crop is
    // within the coded size, even, and halved for the chroma plane; the buffer holds the
    // cropped picture's bytes, the luma plane's size (a multiple of 4, as both sides are even)
    // the offset of the chroma plane.
    unsafe {
        d.cmd_pipeline_barrier2(
            buffer,
            &vk::DependencyInfo::default().image_memory_barriers(&before),
        );
        d.cmd_copy_image_to_buffer(
            buffer,
            image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            target.buffer,
            &regions,
        );
        d.cmd_pipeline_barrier2(
            buffer,
            &vk::DependencyInfo::default()
                .image_memory_barriers(&after)
                .buffer_memory_barriers(&host),
        );
    }
}

/// Records the copy of the DPB picture in slot `from` into slot `to`, whole.
pub(super) fn record_conceal(session: &Session, buffer: vk::CommandBuffer, from: u8, to: u8) {
    let dpb = vk::ImageLayout::VIDEO_DECODE_DPB_KHR;
    let barrier = |layer: u8, from, to, src, dst, access| {
        vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src)
            .dst_stage_mask(dst)
            .dst_access_mask(access)
            .old_layout(from)
            .new_layout(to)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(session.dpb)
            .subresource_range(super::record::layer_range(u32::from(layer), 1))
    };
    let (all, copy) = (
        vk::PipelineStageFlags2::ALL_COMMANDS,
        vk::PipelineStageFlags2::COPY,
    );
    let source = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
    let target = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    let before = [
        barrier(
            from,
            dpb,
            source,
            all,
            copy,
            vk::AccessFlags2::TRANSFER_READ,
        ),
        barrier(to, dpb, target, all, copy, vk::AccessFlags2::TRANSFER_WRITE),
    ];
    let after = [
        barrier(from, source, dpb, copy, all, vk::AccessFlags2::NONE),
        vk::ImageMemoryBarrier2 {
            src_access_mask: vk::AccessFlags2::TRANSFER_WRITE,
            ..barrier(to, target, dpb, copy, all, vk::AccessFlags2::NONE)
        },
    ];
    let [width, height] = session.caps.extent;
    let plane = |aspect, size: [u32; 2]| vk::ImageCopy {
        src_subresource: vk::ImageSubresourceLayers {
            aspect_mask: aspect,
            mip_level: 0,
            base_array_layer: u32::from(from),
            layer_count: 1,
        },
        src_offset: vk::Offset3D::default(),
        dst_subresource: vk::ImageSubresourceLayers {
            aspect_mask: aspect,
            mip_level: 0,
            base_array_layer: u32::from(to),
            layer_count: 1,
        },
        dst_offset: vk::Offset3D::default(),
        extent: vk::Extent3D {
            width: size[0],
            height: size[1],
            depth: 1,
        },
    };
    let regions = [
        plane(vk::ImageAspectFlags::PLANE_0, [width, height]),
        plane(vk::ImageAspectFlags::PLANE_1, [width / 2, height / 2]),
    ];
    let d = &session.device;
    // SAFETY: recording on the copy queue, as for a picture's copy out. Both layers are the
    // DPB image's, distinct (checked by the caller), below its layer count, in the DPB layout
    // between submissions; the image was made with both transfer usages, which the driver
    // allows for it (`DecodeCaps::conceal`). Each plane is copied whole, at its own size.
    unsafe {
        d.cmd_pipeline_barrier2(
            buffer,
            &vk::DependencyInfo::default().image_memory_barriers(&before),
        );
        d.cmd_copy_image(buffer, session.dpb, source, session.dpb, target, &regions);
        d.cmd_pipeline_barrier2(
            buffer,
            &vk::DependencyInfo::default().image_memory_barriers(&after),
        );
    }
}

/// The two planes of the cropped picture in `layer`, packed one after the other.
fn copy_regions(format: &Format, layer: u32) -> [vk::BufferImageCopy; 2] {
    let [x, y, width, height] = format.crop;
    let plane = |aspect, offset, at: [u32; 2], size: [u32; 2]| vk::BufferImageCopy {
        buffer_offset: offset,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: aspect,
            mip_level: 0,
            base_array_layer: layer,
            layer_count: 1,
        },
        image_offset: vk::Offset3D {
            x: i32::try_from(at[0]).unwrap_or(0),
            y: i32::try_from(at[1]).unwrap_or(0),
            z: 0,
        },
        image_extent: vk::Extent3D {
            width: size[0],
            height: size[1],
            depth: 1,
        },
    };
    let luma = u64::from(width) * u64::from(height);
    [
        plane(vk::ImageAspectFlags::PLANE_0, 0, [x, y], [width, height]),
        plane(
            vk::ImageAspectFlags::PLANE_1,
            luma,
            [x / 2, y / 2],
            [width / 2, height / 2],
        ),
    ]
}

#[cfg(test)]
mod tests;
