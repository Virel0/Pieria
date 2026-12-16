//! The Vulkan video headers' AV1 structures for one frame, from its checked plan
//! ([`crate::encode::av1::Av1Frame`]): its picture information with the reference frames it
//! names, and what each DPB slot holds. The values a driver may change and Pieria leaves to it
//! (loop filter levels, CDEF and loop restoration, tiles, the transform mode, interpolation
//! filters) are given as a frame that uses none of them; the driver's choices are read back from
//! what it wrote.

use std::ffi::c_void;
use std::ptr;

use ash::vk::native as std_video;

use super::super::av1::ffi::{
    self, GROUP_INTRA, GROUP_PREDICTIVE, PREDICTION_INTRA_ONLY, PREDICTION_SINGLE_REFERENCE,
    PictureInfo, StdPictureInfo, StdReferenceInfo, picture_flags,
};
use crate::encode::av1::Av1Frame;

const KEY: u32 = std_video::StdVideoAV1FrameType_STD_VIDEO_AV1_FRAME_TYPE_KEY;
const INTER: u32 = std_video::StdVideoAV1FrameType_STD_VIDEO_AV1_FRAME_TYPE_INTER;

/// `WARPEDMODEL_PREC_BITS`: the identity warp's diagonal is 1 << 16 (7.10's defaults).
const WARP_ONE: i32 = 1 << 16;

/// What a DPB slot holds, as the encoder is told: a key or inter frame at `order_hint`, which
/// updated its CDFs at its end and used no segmentation.
pub(super) fn reference_info(order_hint: u8, key: bool) -> StdReferenceInfo {
    StdReferenceInfo {
        flags: 0,
        ref_frame_id: 0,
        frame_type: if key { KEY } else { INTER },
        order_hint,
        reserved1: [0; 3],
        p_extension_header: ptr::null(),
    }
}

/// One frame's AV1 structures. Pointers go between the members, so it's linked in place by
/// [`Av1Headers::link`] and must not move after.
pub(super) struct Av1Headers {
    quantization: std_video::StdVideoAV1Quantization,
    loop_filter: std_video::StdVideoAV1LoopFilter,
    cdef: std_video::StdVideoAV1CDEF,
    restoration: std_video::StdVideoAV1LoopRestoration,
    global_motion: std_video::StdVideoAV1GlobalMotion,
    std: StdPictureInfo,
    info: PictureInfo,
}

impl Av1Headers {
    /// The structures for `f`, a frame of `size`, at quantizer index `constant_q` (0 under rate
    /// control, which chooses).
    pub(super) fn new(f: &Av1Frame, size: [u32; 2], constant_q: u8) -> Self {
        let side = |s: u32| u16::try_from(s.saturating_sub(1)).unwrap_or(u16::MAX);
        let flags = if f.key {
            picture_flags::ERROR_RESILIENT_MODE | picture_flags::SHOW_FRAME
        } else {
            picture_flags::SHOW_FRAME | picture_flags::SHOWABLE_FRAME
        };
        let std = StdPictureInfo {
            flags,
            frame_type: if f.key { KEY } else { INTER },
            frame_presentation_time: 0,
            current_frame_id: 0,
            order_hint: f.order_hint,
            primary_ref_frame: f.primary_ref_frame,
            refresh_frame_flags: f.refresh_frame_flags,
            coded_denom: 0,
            render_width_minus_1: side(size[0]),
            render_height_minus_1: side(size[1]),
            interpolation_filter:
                std_video::StdVideoAV1InterpolationFilter_STD_VIDEO_AV1_INTERPOLATION_FILTER_EIGHTTAP,
            tx_mode: std_video::StdVideoAV1TxMode_STD_VIDEO_AV1_TX_MODE_SELECT,
            delta_q_res: 0,
            delta_lf_res: 0,
            ref_order_hint: f.ref_order_hint,
            ref_frame_idx: f.ref_frame_idx,
            reserved1: [0; 3],
            delta_frame_id_minus_1: [0; 7],
            p_tile_info: ptr::null(),
            p_quantization: ptr::null(),
            // AV1 encoding takes no segmentation (the specification's "Std Picture
            // Information").
            p_segmentation: ptr::null(),
            p_loop_filter: ptr::null(),
            p_cdef: ptr::null(),
            p_loop_restoration: ptr::null(),
            p_global_motion: ptr::null(),
            p_extension_header: ptr::null(),
            p_buffer_removal_times: ptr::null(),
        };
        let info = PictureInfo {
            prediction_mode: if f.key {
                PREDICTION_INTRA_ONLY
            } else {
                PREDICTION_SINGLE_REFERENCE
            },
            rate_control_group: if f.key { GROUP_INTRA } else { GROUP_PREDICTIVE },
            constant_q_index: u32::from(constant_q),
            reference_name_slot_indices: f.reference_name_slots,
            ..Default::default()
        };
        Self {
            quantization: quantization(constant_q),
            loop_filter: loop_filter(),
            cdef: cdef(),
            restoration: std_video::StdVideoAV1LoopRestoration {
                FrameRestorationType: [0; 3],
                // The unit size's base 2 logarithm less 5, as the specification's "Std Picture
                // Information" has it: 64 samples, unused while no plane restores.
                LoopRestorationSize: [1; 3],
            },
            global_motion: identity_motion(),
            std,
            info,
        }
    }

    /// Links the members and gives the picture information, for a `pNext` pointer; valid while
    /// `self` stays where it is.
    pub(super) fn link(&mut self) -> *const c_void {
        self.std.p_quantization = &self.quantization;
        self.std.p_loop_filter = &self.loop_filter;
        self.std.p_cdef = &self.cdef;
        self.std.p_loop_restoration = &self.restoration;
        self.std.p_global_motion = &self.global_motion;
        self.info.p_std_picture_info = &self.std;
        ptr::from_ref(&self.info).cast()
    }
}

/// `base_q_idx` the constant index (or 0), no delta quantizers or matrices.
fn quantization(base_q_idx: u8) -> std_video::StdVideoAV1Quantization {
    std_video::StdVideoAV1Quantization {
        flags: std_video::StdVideoAV1QuantizationFlags {
            _bitfield_align_1: [],
            _bitfield_1: super::super::params::clear(),
        },
        base_q_idx,
        DeltaQYDc: 0,
        DeltaQUDc: 0,
        DeltaQUAc: 0,
        DeltaQVDc: 0,
        DeltaQVAc: 0,
        qm_y: 0,
        qm_u: 0,
        qm_v: 0,
    }
}

/// No filtering, with the reference deltas AV1 sets by default (`setup_past_independence`).
fn loop_filter() -> std_video::StdVideoAV1LoopFilter {
    std_video::StdVideoAV1LoopFilter {
        flags: std_video::StdVideoAV1LoopFilterFlags {
            _bitfield_align_1: [],
            _bitfield_1: super::super::params::clear(),
        },
        loop_filter_level: [0; 4],
        loop_filter_sharpness: 0,
        update_ref_delta: 0,
        loop_filter_ref_deltas: [1, 0, 0, 0, -1, 0, -1, -1],
        update_mode_delta: 0,
        loop_filter_mode_deltas: [0; 2],
    }
}

/// No CDEF strengths, damping 3.
fn cdef() -> std_video::StdVideoAV1CDEF {
    std_video::StdVideoAV1CDEF {
        cdef_damping_minus_3: 0,
        cdef_bits: 0,
        cdef_y_pri_strength: [0; 8],
        cdef_y_sec_strength: [0; 8],
        cdef_uv_pri_strength: [0; 8],
        cdef_uv_sec_strength: [0; 8],
    }
}

/// No global motion: every reference's warp the identity.
fn identity_motion() -> std_video::StdVideoAV1GlobalMotion {
    let identity = [0, 0, WARP_ONE, 0, 0, WARP_ONE];
    std_video::StdVideoAV1GlobalMotion {
        GmType: [0; 8],
        gm_params: [identity; 8],
    }
}

/// The DPB slot informations pointing at `slots`, for `pNext` pointers; valid while `slots` and
/// the returned vector stay where they are.
pub(super) fn slot_infos(slots: &[StdReferenceInfo]) -> Vec<ffi::DpbSlotInfo> {
    slots.iter().map(ffi::DpbSlotInfo::new).collect()
}
