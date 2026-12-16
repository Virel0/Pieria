//! The video coding scope of one picture: binding the session, its parameters and the DPB
//! pictures, setting rate control and the quality level before the first picture, and the
//! encode itself inside its feedback query.
//!
//! Every structure these commands name is kept in a [`Recorded`] until the GPU is done with the
//! command buffer, as the decoder does: NVIDIA's driver (580) read a decode's structures after
//! the command returned (docs/observations/vulkan-h264-decode.md), and Vulkan Video doesn't say
//! an encode's are read only during the call.

use std::ffi::c_void;
use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

use super::super::av1::ffi;
use super::headers::{Headers, reference_info};
use super::headers_av1::{self, Av1Headers};
use super::headers_h265::{self, H265Headers, SliceTools};
use super::record::RateState;
use super::{Encoder, Slot};
use crate::encode::{Picture, RateControl, av1, picture};

/// The codec's own structures for one picture: what each DPB slot holds, the DPB slot
/// information pointing at it, the pictures left in the group, and the picture's headers.
pub(super) enum Parts {
    H264 {
        std_slots: Vec<std_video::StdVideoEncodeH264ReferenceInfo>,
        dpb_infos: Vec<vk::VideoEncodeH264DpbSlotInfoKHR<'static>>,
        gop: vk::VideoEncodeH264GopRemainingFrameInfoKHR<'static>,
        headers: Headers,
    },
    H265 {
        std_slots: Vec<std_video::StdVideoEncodeH265ReferenceInfo>,
        dpb_infos: Vec<vk::VideoEncodeH265DpbSlotInfoKHR<'static>>,
        gop: vk::VideoEncodeH265GopRemainingFrameInfoKHR<'static>,
        headers: H265Headers,
    },
    Av1 {
        std_slots: Vec<ffi::StdReferenceInfo>,
        dpb_infos: Vec<ffi::DpbSlotInfo>,
        gop: ffi::GopRemainingFrameInfo,
        headers: Box<Av1Headers>,
    },
}

impl Parts {
    /// Points each DPB slot information at its slot's contents, and gives the slot
    /// informations, for `pNext` pointers; valid while `self` stays where it is.
    fn link_slots(&mut self) -> Vec<*const c_void> {
        match self {
            Self::H264 {
                std_slots,
                dpb_infos,
                ..
            } => {
                *dpb_infos = std_slots
                    .iter()
                    .map(|s| vk::VideoEncodeH264DpbSlotInfoKHR {
                        p_std_reference_info: s,
                        ..Default::default()
                    })
                    .collect();
                dpb_infos.iter().map(|d| ptr::from_ref(d).cast()).collect()
            }
            Self::H265 {
                std_slots,
                dpb_infos,
                ..
            } => {
                *dpb_infos = std_slots
                    .iter()
                    .map(|s| vk::VideoEncodeH265DpbSlotInfoKHR {
                        p_std_reference_info: s,
                        ..Default::default()
                    })
                    .collect();
                dpb_infos.iter().map(|d| ptr::from_ref(d).cast()).collect()
            }
            Self::Av1 {
                std_slots,
                dpb_infos,
                ..
            } => {
                *dpb_infos = headers_av1::slot_infos(std_slots);
                dpb_infos.iter().map(|d| ptr::from_ref(d).cast()).collect()
            }
        }
    }

    /// The pictures left in the group, for a `pNext` pointer.
    fn gop(&self) -> *const c_void {
        match self {
            Self::H264 { gop, .. } => ptr::from_ref(gop).cast(),
            Self::H265 { gop, .. } => ptr::from_ref(gop).cast(),
            Self::Av1 { gop, .. } => ptr::from_ref(gop).cast(),
        }
    }

    /// Links the picture's headers and gives the codec's picture information.
    fn link_picture(&mut self) -> *const c_void {
        match self {
            Self::H264 { headers, .. } => headers.link(),
            Self::H265 { headers, .. } => headers.link(),
            Self::Av1 { headers, .. } => headers.link(),
        }
    }
}

/// Every structure one picture's coding scope names, each at an address that doesn't move: in
/// a box, or in a vector filled before any pointer to it is taken and never changed after. The
/// pointers between them are raw, so the `'static` lifetimes claim nothing; the slot keeps the
/// box until the fence of the encode that names them has been waited for.
pub(super) struct Recorded {
    /// The picture to reconstruct, then the reference, as layers of the DPB image.
    resources: Vec<vk::VideoPictureResourceInfoKHR<'static>>,
    /// The codec's structures: what the slots hold, the headers.
    parts: Parts,
    /// The setup slot, then the reference's, each chaining the codec's DPB slot information.
    slots: Vec<vk::VideoReferenceSlotInfoKHR<'static>>,
    /// What the coding scope binds: the picture to reconstruct, not yet in a slot (-1), then
    /// the reference in its slot.
    bound: Vec<vk::VideoReferenceSlotInfoKHR<'static>>,
    rate: RateState,
    quality: vk::VideoEncodeQualityLevelInfoKHR<'static>,
    control: vk::VideoCodingControlInfoKHR<'static>,
    begin: vk::VideoBeginCodingInfoKHR<'static>,
    encode: vk::VideoEncodeInfoKHR<'static>,
    end: vk::VideoEndCodingInfoKHR<'static>,
}

impl Encoder<'_> {
    fn resource(&self, view: vk::ImageView) -> vk::VideoPictureResourceInfoKHR<'static> {
        let [width, height] = self.plan.picture_extent();
        vk::VideoPictureResourceInfoKHR {
            coded_extent: vk::Extent2D { width, height },
            image_view_binding: view,
            ..Default::default()
        }
    }

    fn dpb_view(&self, slot: u8) -> vk::ImageView {
        self.dpb_views
            .get(usize::from(slot))
            .copied()
            .unwrap_or_default()
    }

    /// The codec's structures for `p`, at `position` in its segment.
    fn parts(&self, position: u32, p: &Picture) -> Parts {
        let constant_qp = match self.plan.settings.rate_control {
            RateControl::ConstantQp(qp) => i32::from(qp),
            RateControl::Cbr(_) | RateControl::Vbr(_) => 0,
        };
        let remaining = self.plan.settings.gop.saturating_sub(position);
        let (gop_i, gop_p) = (u32::from(p.idr), remaining.saturating_sub(u32::from(p.idr)));
        if self.plan.codec.is_av1() {
            return self.av1_parts(position, (gop_i, gop_p));
        }
        if let Some(tools) = self.plan.h265.filter(|_| self.plan.codec.is_hevc()) {
            let poc = i32::try_from(position).unwrap_or(i32::MAX);
            let mut std_slots = vec![headers_h265::reference_info(p.idr, poc)];
            if p.reference_slot.is_some() {
                std_slots.push(headers_h265::reference_info(position == 1, poc - 1));
            }
            let tools = SliceTools {
                sao: tools.sao,
                temporal_mvp: tools.temporal_mvp,
            };
            return Parts::H265 {
                std_slots,
                dpb_infos: Vec::new(),
                gop: vk::VideoEncodeH265GopRemainingFrameInfoKHR {
                    use_gop_remaining_frames: vk::TRUE,
                    gop_remaining_i: gop_i,
                    gop_remaining_p: gop_p,
                    gop_remaining_b: 0,
                    ..Default::default()
                },
                headers: H265Headers::new(p, poc, tools, constant_qp),
            };
        }
        let before = picture(
            position.saturating_sub(1),
            self.segments,
            self.plan.log2_max_frame_num,
        );
        let mut std_slots = vec![reference_info(p)];
        if p.reference_slot.is_some() {
            std_slots.push(reference_info(&before));
        }
        Parts::H264 {
            std_slots,
            dpb_infos: Vec::new(),
            gop: vk::VideoEncodeH264GopRemainingFrameInfoKHR {
                use_gop_remaining_frames: vk::TRUE,
                gop_remaining_i: gop_i,
                gop_remaining_p: gop_p,
                gop_remaining_b: 0,
                ..Default::default()
            },
            headers: Headers::new(p, p.reference_slot, constant_qp),
        }
    }

    /// AV1's structures for the frame at `position` in its segment ([`av1::frame`], checked
    /// before it was submitted), with `gop_left` intra and predicted frames left in the group.
    fn av1_parts(&self, position: u32, gop_left: (u32, u32)) -> Parts {
        let names = self
            .plan
            .av1
            .map_or(1, |t| t.caps.single_reference_name_mask);
        let f = av1::frame(position, names);
        let constant_q = match self.plan.settings.rate_control {
            RateControl::ConstantQp(q) => q,
            RateControl::Cbr(_) | RateControl::Vbr(_) => 0,
        };
        let mut std_slots = vec![headers_av1::reference_info(f.order_hint, f.key)];
        if let Some((hint, key)) = f.reference {
            std_slots.push(headers_av1::reference_info(hint, key));
        }
        Parts::Av1 {
            std_slots,
            dpb_infos: Vec::new(),
            gop: ffi::GopRemainingFrameInfo::new(gop_left.0, gop_left.1),
            headers: Box::new(Av1Headers::new(&f, self.plan.picture_extent(), constant_q)),
        }
    }

    /// The structures that encode `p`, at `position` in its segment, from `slot`.
    fn recorded(&self, slot: &Slot, position: u32, p: &Picture) -> Box<Recorded> {
        let mut indices = vec![p.setup_slot];
        indices.extend(p.reference_slot);
        let mut r = Box::new(Recorded {
            resources: indices
                .iter()
                .map(|&i| self.resource(self.dpb_view(i)))
                .collect(),
            parts: self.parts(position, p),
            slots: Vec::new(),
            bound: Vec::new(),
            rate: RateState::new(self),
            quality: vk::VideoEncodeQualityLevelInfoKHR::default()
                .quality_level(self.plan.settings.quality_level),
            control: vk::VideoCodingControlInfoKHR::default(),
            begin: vk::VideoBeginCodingInfoKHR::default(),
            encode: vk::VideoEncodeInfoKHR::default(),
            end: vk::VideoEndCodingInfoKHR::default(),
        });
        let dpb_infos = r.parts.link_slots();
        r.slots = r
            .resources
            .iter()
            .zip(dpb_infos)
            .zip(&indices)
            .map(|((resource, dpb), &i)| vk::VideoReferenceSlotInfoKHR {
                p_next: dpb,
                slot_index: i32::from(i),
                p_picture_resource: resource,
                ..Default::default()
            })
            .collect();
        r.bound = r
            .slots
            .iter()
            .enumerate()
            .map(|(n, s)| vk::VideoReferenceSlotInfoKHR {
                p_next: ptr::null(),
                slot_index: if n == 0 { -1 } else { s.slot_index },
                ..*s
            })
            .collect();
        self.link(&mut r, slot);
        r
    }

    /// Points `r`'s coding scope and encode at the structures they chain.
    fn link(&self, r: &mut Recorded, slot: &Slot) {
        let after_rate = if self.gop_remaining {
            r.parts.gop()
        } else {
            ptr::null()
        };
        // Rate control goes on the coding control before the first picture, and on every
        // later scope's beginning: each recording uses one of the two.
        let begin_next = if self.started {
            r.rate.link(after_rate)
        } else {
            r.control = vk::VideoCodingControlInfoKHR {
                p_next: r.rate.link(ptr::from_ref(&r.quality).cast()),
                flags: vk::VideoCodingControlFlagsKHR::RESET
                    | vk::VideoCodingControlFlagsKHR::ENCODE_RATE_CONTROL
                    | vk::VideoCodingControlFlagsKHR::ENCODE_QUALITY_LEVEL,
                ..Default::default()
            };
            after_rate
        };
        r.begin = vk::VideoBeginCodingInfoKHR {
            p_next: begin_next,
            video_session: self.session,
            video_session_parameters: self.parameters,
            reference_slot_count: u32::try_from(r.bound.len()).unwrap_or(0),
            p_reference_slots: r.bound.as_ptr(),
            ..Default::default()
        };
        let references = r.slots.get(1..).unwrap_or(&[]);
        r.encode = vk::VideoEncodeInfoKHR {
            p_next: r.parts.link_picture(),
            dst_buffer: slot.bitstream.buffer,
            dst_buffer_offset: 0,
            dst_buffer_range: self.plan.bitstream_capacity,
            src_picture_resource: self.resource(slot.source_view),
            p_setup_reference_slot: r.slots.first().map_or(ptr::null(), ptr::from_ref),
            reference_slot_count: u32::try_from(references.len()).unwrap_or(0),
            p_reference_slots: references.as_ptr(),
            ..Default::default()
        };
    }

    /// Records the coding scope of `p`, at `position` in its segment, from `slot` with feedback
    /// in query `query`, and gives the structures it names, to keep until the GPU is done with
    /// `cmd`.
    pub(super) fn record_coding(
        &self,
        cmd: vk::CommandBuffer,
        slot: &Slot,
        query: u32,
        position: u32,
        p: &Picture,
    ) -> Box<Recorded> {
        let r = self.recorded(slot, position, p);
        let f = self.video.fp();
        // SAFETY: `cmd` is recording on the encode family, which supports the codec's encoding, as
        // the session was created for (VUID-vkCmdBeginVideoCodingKHR-commandBuffer-07231),
        // outside any coding scope. The parameters belong to the session. The bound pictures
        // are distinct layers of the DPB image, in the DPB layout, of the coded size; the
        // reference is bound to the slot its picture was reconstructed in, active since (the
        // picture before for H.264 and H.265, the segment's key frame for AV1), and the picture
        // to reconstruct is bound without a slot (-1). Once rate control has
        // been set, the state chained here is the same as was set
        // (VUID-vkCmdBeginVideoCodingKHR-pBeginInfo-08254); the remaining-pictures structure is
        // chained only for a driver that asks for it. Every structure is in `r`, which the
        // caller keeps until the GPU is done with the command buffer.
        unsafe { (f.cmd_begin_video_coding_khr)(cmd, &r.begin) };
        if !self.started {
            // SAFETY: inside the session's first coding scope, as a reset must be
            // (VUID-vkCmdControlVideoCodingKHR-flags-07017). Rate control is chained, as
            // ENCODE_RATE_CONTROL requires, in a mode the driver offers, with one layer for CBR
            // and VBR whose average is no more than its peak, the peak no more than the
            // driver's maximum, CBR's peak equal to its average, a non-zero frame rate and an
            // initial buffer smaller than the buffer; constant QP has no layers and no H.264
            // rate control of the codec's own. The quality level is below the driver's count, as
            // ENCODE_QUALITY_LEVEL requires, and is the one the session parameters were created
            // with. Every structure is in `r`, kept as above.
            unsafe { (f.cmd_control_video_coding_khr)(cmd, &r.control) };
        }
        self.record_encode_command(cmd, query, &r);
        // SAFETY: inside the coding scope begun above, with no query active.
        unsafe { (f.cmd_end_video_coding_khr)(cmd, &r.end) };
        r
    }

    /// The encode, inside its feedback query.
    fn record_encode_command(&self, cmd: vk::CommandBuffer, query: u32, r: &Recorded) {
        let d = &self.device;
        let encode = self.encode.fp().cmd_encode_video_khr;
        // SAFETY: inside the coding scope, with the query reset outside it and begun with no
        // flags, one encode inside, as encode feedback queries require. The source view is the
        // slot's image in the profile's format, of the coded size, in the encode source layout after the copy the
        // submission waits for. The setup slot names the picture bound without a slot, and the
        // reference the slot bound with it; each chains the codec's DPB slot information. The
        // codec's picture information has one slice (segment) of the picture's type, with QP 0
        // under rate control or the planned QP, within the driver's range, without it; a P
        // picture lists one reference in list 0, within the driver's maximum, and an IDR
        // picture none. AV1's binds each name the driver takes to the key frame's slot, a
        // reference frame holding it, or none for a key frame; its primary reference frame is
        // named or none; no segmentation, OBU extension header or CDF-only reference is asked
        // for; all checked before the submission (`crate::encode::av1::check_frame`). The
        // destination range is the whole bitstream buffer, a multiple of the driver's
        // alignment. Every structure is in `r`, which the caller keeps until the GPU is done
        // with the command buffer.
        unsafe {
            d.cmd_begin_query(cmd, self.query_pool, query, vk::QueryControlFlags::empty());
            encode(cmd, &r.encode);
            d.cmd_end_query(cmd, self.query_pool, query);
        }
    }
}
