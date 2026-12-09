//! The video coding scope of one picture: binding the session, its parameters and the DPB
//! pictures, setting rate control and the quality level before the first picture, and the
//! encode itself inside its feedback query.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::headers::{Headers, reference_info};
use super::record::RateState;
use super::{Encoder, Slot};
use crate::encode::{Picture, RateControl, picture};

/// A DPB slot as the encode names it: its number, picture and H.264 information.
struct DpbSlot<'a> {
    resource: vk::VideoPictureResourceInfoKHR<'a>,
    h264: vk::VideoEncodeH264DpbSlotInfoKHR<'a>,
    index: i32,
}

impl DpbSlot<'_> {
    fn info(&self) -> vk::VideoReferenceSlotInfoKHR<'_> {
        vk::VideoReferenceSlotInfoKHR {
            p_next: ptr::from_ref(&self.h264).cast(),
            slot_index: self.index,
            p_picture_resource: &self.resource,
            ..Default::default()
        }
    }
}

impl Encoder<'_> {
    fn resource(&self, view: vk::ImageView) -> vk::VideoPictureResourceInfoKHR<'static> {
        let [width, height] = self.plan.coded_extent;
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

    /// Records the coding scope of `p`, at `position` in its segment, from `slot` with feedback
    /// in query `query`.
    pub(super) fn record_coding(
        &self,
        cmd: vk::CommandBuffer,
        slot: &Slot,
        query: u32,
        position: u32,
        p: &Picture,
    ) {
        let setup_std = reference_info(p);
        let setup = DpbSlot {
            resource: self.resource(self.dpb_view(p.setup_slot)),
            h264: vk::VideoEncodeH264DpbSlotInfoKHR::default().std_reference_info(&setup_std),
            index: i32::from(p.setup_slot),
        };
        let before = picture(
            position.saturating_sub(1),
            self.segments,
            self.plan.log2_max_frame_num,
        );
        let reference_std = reference_info(&before);
        let reference = p.reference_slot.map(|r| DpbSlot {
            resource: self.resource(self.dpb_view(r)),
            h264: vk::VideoEncodeH264DpbSlotInfoKHR::default().std_reference_info(&reference_std),
            index: i32::from(r),
        });
        // Binding: the picture to reconstruct, not yet in a slot, and the one referred to.
        let mut bound = vec![vk::VideoReferenceSlotInfoKHR {
            slot_index: -1,
            p_picture_resource: &setup.resource,
            ..Default::default()
        }];
        bound.extend(reference.iter().map(|r| vk::VideoReferenceSlotInfoKHR {
            slot_index: r.index,
            p_picture_resource: &r.resource,
            ..Default::default()
        }));
        let mut rate = RateState::new(self);
        let remaining = self.plan.settings.gop.saturating_sub(position);
        let gop = vk::VideoEncodeH264GopRemainingFrameInfoKHR {
            use_gop_remaining_frames: vk::TRUE,
            gop_remaining_i: u32::from(p.idr),
            gop_remaining_p: remaining.saturating_sub(u32::from(p.idr)),
            gop_remaining_b: 0,
            ..Default::default()
        };
        let after_rate = if self.gop_remaining {
            ptr::from_ref(&gop).cast::<c_void>()
        } else {
            ptr::null()
        };
        let begin = vk::VideoBeginCodingInfoKHR {
            p_next: if self.started {
                rate.link(after_rate)
            } else {
                after_rate
            },
            video_session: self.session,
            video_session_parameters: self.parameters,
            reference_slot_count: u32::try_from(bound.len()).unwrap_or(0),
            p_reference_slots: bound.as_ptr(),
            ..Default::default()
        };
        let f = self.video.fp();
        // SAFETY: `cmd` is recording on the encode family, which supports H.264 encoding, as
        // the session was created for (VUID-vkCmdBeginVideoCodingKHR-commandBuffer-07231),
        // outside any coding scope. The parameters belong to the session. The bound pictures
        // are distinct layers of the DPB image, in the DPB layout, of the coded size; the
        // reference is bound to the slot the picture before was reconstructed in, active since,
        // and the picture to reconstruct is bound without a slot (-1). Once rate control has
        // been set, the state chained here is the same as was set
        // (VUID-vkCmdBeginVideoCodingKHR-pBeginInfo-08254); the remaining-pictures structure is
        // chained only for a driver that asks for it. Every structure lives until the call
        // returns.
        unsafe { (f.cmd_begin_video_coding_khr)(cmd, &begin) };
        if !self.started {
            self.record_control(cmd);
        }
        self.record_encode_command(cmd, slot, query, p, &setup, reference.as_ref());
        let end = vk::VideoEndCodingInfoKHR::default();
        // SAFETY: inside the coding scope begun above, with no query active.
        unsafe { (f.cmd_end_video_coding_khr)(cmd, &end) };
    }

    /// Resets the session and sets rate control and the quality level, before its first
    /// picture.
    fn record_control(&self, cmd: vk::CommandBuffer) {
        let mut rate = RateState::new(self);
        let quality = vk::VideoEncodeQualityLevelInfoKHR::default()
            .quality_level(self.plan.settings.quality_level);
        let control = vk::VideoCodingControlInfoKHR {
            p_next: rate.link(ptr::from_ref(&quality).cast()),
            flags: vk::VideoCodingControlFlagsKHR::RESET
                | vk::VideoCodingControlFlagsKHR::ENCODE_RATE_CONTROL
                | vk::VideoCodingControlFlagsKHR::ENCODE_QUALITY_LEVEL,
            ..Default::default()
        };
        let f = self.video.fp();
        // SAFETY: inside the session's first coding scope, as a reset must be
        // (VUID-vkCmdControlVideoCodingKHR-flags-07017). Rate control is chained, as
        // ENCODE_RATE_CONTROL requires, in a mode the driver offers, with one layer for CBR and
        // VBR whose average is no more than its peak, the peak no more than the driver's maximum,
        // CBR's peak equal to its average, a non-zero frame rate and an initial buffer smaller
        // than the buffer; constant QP has no layers and no H.264 rate control. The quality
        // level is below the driver's count, as ENCODE_QUALITY_LEVEL requires, and is the one
        // the session parameters were created with.
        unsafe { (f.cmd_control_video_coding_khr)(cmd, &control) };
    }

    /// The encode, inside its feedback query.
    fn record_encode_command(
        &self,
        cmd: vk::CommandBuffer,
        slot: &Slot,
        query: u32,
        p: &Picture,
        setup: &DpbSlot<'_>,
        reference: Option<&DpbSlot<'_>>,
    ) {
        let constant_qp = match self.plan.settings.rate_control {
            RateControl::ConstantQp(qp) => i32::from(qp),
            RateControl::Cbr(_) | RateControl::Vbr(_) => 0,
        };
        let mut headers = Headers::new(p, p.reference_slot, constant_qp);
        let setup_info = setup.info();
        let references: Vec<vk::VideoReferenceSlotInfoKHR<'_>> =
            reference.iter().map(|r| r.info()).collect();
        let info = vk::VideoEncodeInfoKHR {
            p_next: headers.link(),
            dst_buffer: slot.bitstream.buffer,
            dst_buffer_offset: 0,
            dst_buffer_range: self.plan.bitstream_capacity,
            src_picture_resource: self.resource(slot.source_view),
            p_setup_reference_slot: &setup_info,
            reference_slot_count: u32::try_from(references.len()).unwrap_or(0),
            p_reference_slots: references.as_ptr(),
            ..Default::default()
        };
        let d = &self.device;
        let encode = self.encode.fp().cmd_encode_video_khr;
        // SAFETY: inside the coding scope, with the query reset outside it and begun with no
        // flags, one encode inside, as encode feedback queries require. The source view is the
        // slot's NV12 image, of the coded size, in the encode source layout after the copy the
        // submission waits for. The setup slot names the picture bound without a slot, and the
        // reference the slot bound with it; each chains H.264's DPB slot information. The
        // H.264 picture information has one slice of the picture's type, with QP 0 under rate
        // control or the planned QP, within the driver's range, without it; a P picture lists
        // one reference in list 0, within the driver's maximum, and an IDR picture none. The
        // destination range is the whole bitstream buffer, a multiple of the driver's
        // alignment. Every structure lives until the call returns.
        unsafe {
            d.cmd_begin_query(cmd, self.query_pool, query, vk::QueryControlFlags::empty());
            encode(cmd, &info);
            d.cmd_end_query(cmd, self.query_pool, query);
        }
    }
}
