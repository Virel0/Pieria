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

use super::Session;
use crate::decode::{DecodeError, Format};

/// The structures of one decode that every codec has: the pictures of the slots, each slot's
/// description, the slots the coding scope binds, the scope's beginning and the decode. Every
/// address they point to doesn't move: the vectors are filled before any pointer to them is
/// taken and never changed after, and the codec's structures they point to are in a box. The
/// pointers are raw, so the `'static` lifetimes claim nothing; the whole is kept until the GPU
/// is done with the command buffer that names them.
pub(super) struct Scope {
    resources: Vec<vk::VideoPictureResourceInfoKHR<'static>>,
    slots: Vec<vk::VideoReferenceSlotInfoKHR<'static>>,
    /// What the coding scope binds: each reference in its slot, then the picture to decode
    /// into, without one (-1).
    bound: Vec<vk::VideoReferenceSlotInfoKHR<'static>>,
    begin: vk::VideoBeginCodingInfoKHR<'static>,
    decode: vk::VideoDecodeInfoKHR<'static>,
}

/// What a decode's [`Scope`] is made from, besides the session.
pub(super) struct ScopeParts<'a> {
    /// The slot decoded into, then each reference's.
    pub(super) slots: &'a [u8],
    /// The coded size of the picture in each slot of `slots`, in the same order.
    pub(super) extents: &'a [[u32; 2]],
    /// The codec's description of each slot of `slots`, in the same order: a DPB slot
    /// information structure, which must not move while the scope is kept.
    pub(super) dpb_infos: &'a [*const std::ffi::c_void],
    /// The codec's picture information structure, likewise.
    pub(super) picture: *const std::ffi::c_void,
    /// The buffer holding the picture's slices, and how many bytes of it to decode.
    pub(super) source: vk::Buffer,
    pub(super) range: u64,
}

impl Scope {
    /// The structures of the decode `parts` describe.
    pub(super) fn new(session: &Session, parts: &ScopeParts<'_>) -> Self {
        let mut s = Self {
            resources: parts
                .slots
                .iter()
                .zip(parts.extents)
                .map(|(&slot, &extent)| session.resource(slot, extent, false))
                .collect(),
            slots: Vec::new(),
            bound: Vec::new(),
            begin: vk::VideoBeginCodingInfoKHR::default(),
            decode: vk::VideoDecodeInfoKHR::default(),
        };
        s.slots = s
            .resources
            .iter()
            .zip(parts.dpb_infos)
            .zip(parts.slots)
            .map(|((resource, &dpb), &slot)| vk::VideoReferenceSlotInfoKHR {
                p_next: dpb,
                slot_index: i32::from(slot),
                p_picture_resource: resource,
                ..Default::default()
            })
            .collect();
        // The references, then the picture to decode into, which isn't in its slot yet.
        let mut bound: Vec<_> = s
            .slots
            .iter()
            .skip(1)
            .map(|r| vk::VideoReferenceSlotInfoKHR {
                p_next: ptr::null(),
                ..*r
            })
            .collect();
        bound.extend(
            s.resources
                .first()
                .map(|resource| vk::VideoReferenceSlotInfoKHR {
                    slot_index: -1,
                    p_picture_resource: resource,
                    ..Default::default()
                }),
        );
        s.bound = bound;
        s.begin = vk::VideoBeginCodingInfoKHR {
            video_session: session.session,
            video_session_parameters: session.parameters.handle,
            reference_slot_count: u32::try_from(s.bound.len()).unwrap_or(0),
            p_reference_slots: s.bound.as_ptr(),
            ..Default::default()
        };
        let references = s.slots.get(1..).unwrap_or(&[]);
        let target = parts.slots.first().copied().unwrap_or(0);
        let extent = parts.extents.first().copied().unwrap_or_default();
        s.decode = vk::VideoDecodeInfoKHR {
            p_next: parts.picture,
            src_buffer: parts.source,
            src_buffer_offset: 0,
            src_buffer_range: parts.range,
            dst_picture_resource: session.resource(target, extent, true),
            p_setup_reference_slot: s.slots.first().map_or(ptr::null(), ptr::from_ref),
            reference_slot_count: u32::try_from(references.len()).unwrap_or(0),
            p_reference_slots: references.as_ptr(),
            ..Default::default()
        };
        s
    }
}

/// Every structure one decode names, kept until the GPU is done with its command buffer.
pub(crate) enum Recorded {
    H264(Box<super::h264::Recorded>),
    H265(Box<super::h265::Recorded>),
    Av1(Box<super::av1::Recorded>),
    Vp9(Box<super::vp9::Recorded>),
}

impl Recorded {
    /// The scope to record.
    fn scope(&self) -> Option<&Scope> {
        match self {
            Self::H264(r) => r.scope(),
            Self::H265(r) => r.scope(),
            Self::Av1(r) => r.scope(),
            Self::Vp9(r) => r.scope(),
        }
    }
}

impl Session {
    /// The picture in layer `slot` of the DPB image, or of the image decoded into when they
    /// are distinct, of coded size `extent`.
    pub(super) fn resource(
        &self,
        slot: u8,
        extent: [u32; 2],
        decoded: bool,
    ) -> vk::VideoPictureResourceInfoKHR<'static> {
        let views = match (&self.output, decoded) {
            (Some((_, views)), true) => views,
            _ => &self.dpb_views,
        };
        let [width, height] = extent;
        vk::VideoPictureResourceInfoKHR {
            coded_extent: vk::Extent2D { width, height },
            image_view_binding: views.get(usize::from(slot)).copied().unwrap_or_default(),
            ..Default::default()
        }
    }
}

/// Checks a picture's slot and its references' against the session: each below its slots,
/// distinct, no more than its active references.
pub(super) fn check_slots(
    session: &Session,
    slot: u8,
    references: &[u8],
) -> Result<(), DecodeError> {
    let slots = session.format.slots;
    let distinct = references
        .iter()
        .enumerate()
        .all(|(i, r)| *r != slot && !references.get(..i).unwrap_or(&[]).contains(r));
    if slot >= slots
        || references.iter().any(|&r| r >= slots)
        || !distinct
        || references.len() > usize::from(session.format.references)
    {
        return Err(DecodeError::Internal(
            "a picture's slots past the session's",
        ));
    }
    Ok(())
}

/// Checks slice offsets rise and lie inside a bitstream of `length` bytes, each before a
/// start code and some bytes of a slice.
pub(super) fn check_offsets(offsets: &[u32], length: usize) -> Result<(), DecodeError> {
    let rising = offsets.windows(2).all(|w| w.first() < w.get(1));
    let inside = offsets
        .iter()
        .all(|&o| usize::try_from(o).is_ok_and(|o| o.saturating_add(3) < length));
    if offsets.is_empty() || !rising || !inside {
        return Err(DecodeError::Internal("slice offsets past the bitstream"));
    }
    Ok(())
}

/// Records the video coding scope that decodes a picture, as `recorded` describes it, reporting
/// its status in `query` if given; the caller keeps `recorded` until the GPU is done with
/// `buffer`.
pub(super) fn record(
    session: &Session,
    buffer: vk::CommandBuffer,
    recorded: &Recorded,
    query: Option<(vk::QueryPool, u32)>,
) {
    let Some(r) = recorded.scope() else {
        return;
    };
    let f = session.video.fp();
    // SAFETY: `buffer` is recording on the decode family, which supports the codec's decoding,
    // as the session was created for (VUID-vkCmdBeginVideoCodingKHR-commandBuffer-07231),
    // outside any coding scope. The parameters belong to the session and hold the picture's
    // parameter sets. The bound pictures are distinct layers of the DPB image, in the DPB
    // layout, no larger than the session's size; each reference is bound to the slot the
    // stream's buffer keeps it in, distinct slots below the session's count, no more than its
    // active references (`Picture::check`); the picture to decode into is bound without a slot
    // (-1). Every structure is in `recorded`, which the caller keeps until the GPU is done with
    // the command buffer.
    unsafe { (f.cmd_begin_video_coding_khr)(buffer, &r.begin) };
    if !session.started {
        let control =
            vk::VideoCodingControlInfoKHR::default().flags(vk::VideoCodingControlFlagsKHR::RESET);
        // SAFETY: inside the session's first coding scope, as a reset must be
        // (VUID-vkCmdControlVideoCodingKHR-flags-07017).
        unsafe { (f.cmd_control_video_coding_khr)(buffer, &control) };
    }
    let decode = session.decode.fp().cmd_decode_video_khr;
    if let Some((pool, index)) = query {
        // SAFETY: inside the coding scope; a result status query of a pool made with the
        // session's profile, reset before the scope began (`Session::record_status_reset`),
        // not active, and ended below around one decode (VUID-vkCmdBeginQuery-queryType-07126
        // and -07128).
        unsafe {
            session
                .device
                .cmd_begin_query(buffer, pool, index, vk::QueryControlFlags::empty())
        };
    }
    // SAFETY: inside the coding scope. The source is a decode source buffer for the profile,
    // the range from offset 0 (aligned) a multiple of the driver's size alignment within the
    // buffer, holding the picture's slices, each at an offset below the range, after a start
    // code (`Picture::check`). The output is the slot's DPB picture (the same as the setup
    // picture where they coincide, in the DPB layout) or its layer of the picture decoded into
    // (in the decode output layout). The setup slot names the picture bound without a slot;
    // each reference the slot it was bound with; each chains the codec's DPB slot information,
    // and the decode chains the codec's picture information. Every structure is in `recorded`,
    // kept as above.
    unsafe { decode(buffer, &r.decode) };
    if let Some((pool, index)) = query {
        // SAFETY: the query begun above, in the same coding scope.
        unsafe { session.device.cmd_end_query(buffer, pool, index) };
    }
    let end = vk::VideoEndCodingInfoKHR::default();
    // SAFETY: inside the coding scope begun above.
    unsafe { (f.cmd_end_video_coding_khr)(buffer, &end) };
}

/// Records the copy of the picture in `slot`, cropped as `format` says, into readback buffer
/// number `readback`: NV12 or P010, the luma plane then the chroma plane, which starts at
/// [`chroma_offset`].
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
    let regions = copy_regions(format, layer, session.profile.sample_bytes());
    let d = &session.device;
    // SAFETY: recording on the copy queue, whose family copies parts of images (its transfer
    // granularity is 1x1x1, or it is a graphics or compute family) and supports the stages and
    // accesses named; ALL_COMMANDS is valid on any queue. The image is this device's, the
    // layer the slot's, in `layout` between submissions (each submission waits for the one
    // before through the timeline semaphore, which orders the layout changes), and shared
    // concurrently or owned by this family. The regions lie inside the layer: the crop is
    // within the coded size, starts at an even sample, and is halved, rounding up, for the
    // chroma plane, which the layer's even size holds; the buffer holds the cropped picture's
    // bytes and the padding before its chroma plane (`chroma_offset`, `chroma_bytes`), the
    // chroma plane's offset a multiple of 4, so of its 2 or 4-byte texels.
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

/// Where the chroma plane of a picture `size` samples across and down, each `sample_bytes`
/// long, starts in a readback buffer: after the luma plane, at a multiple of 4 bytes, as a copy
/// into a buffer must start at a multiple of a texel (2 bytes for NV12's chroma, 4 for P010's).
/// Only a picture of odd width and height leaves bytes between the two.
pub(super) fn chroma_offset(size: [u32; 2], sample_bytes: u64) -> u64 {
    let [width, height] = size.map(u64::from);
    (width * height * sample_bytes).next_multiple_of(4)
}

/// The bytes of the chroma plane of a picture `size` samples across and down: half as many
/// rows and pairs of samples, rounding up.
pub(super) fn chroma_bytes(size: [u32; 2], sample_bytes: u64) -> u64 {
    let [width, height] = size.map(|s| u64::from(s.div_ceil(2)));
    width * height * 2 * sample_bytes
}

/// The two planes of the cropped picture in `layer`, the chroma plane at [`chroma_offset`],
/// each sample `sample_bytes` long.
fn copy_regions(format: &Format, layer: u32, sample_bytes: u64) -> [vk::BufferImageCopy; 2] {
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
    let chroma = chroma_offset([width, height], sample_bytes);
    [
        plane(vk::ImageAspectFlags::PLANE_0, 0, [x, y], [width, height]),
        plane(
            vk::ImageAspectFlags::PLANE_1,
            chroma,
            [x / 2, y / 2],
            [width.div_ceil(2), height.div_ceil(2)],
        ),
    ]
}
