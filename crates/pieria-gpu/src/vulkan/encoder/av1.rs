//! AV1's session parameters for the encoder: the sequence header Pieria asks for
//! (`crate::encode::av1::sequence_header`) in the Vulkan video headers' structures, with its one
//! operating point, then read back as the driver encodes it and checked.
//!
//! The AV1 decoder builds the same `StdVideoAV1SequenceHeader` from a stream's header; this
//! builds it from the plan's, apart, so the encoder doesn't reach into the decoder's modules.

pub(super) mod ffi;

use std::ptr;

use ash::vk;
use ash::vk::native as std_video;
use pieria_core::Limits;
use pieria_headers::av1::SequenceHeader;

use self::ffi::{SessionParametersCreateInfo, StdOperatingPointInfo};
use super::params::clear;
use super::session::check;
use super::{Encoder, Owned};
use crate::encode::EncodeError;
use crate::encode::av1::{check_sequence_header, sequence_header};

/// The sequence header and what it points to. Pointers go between the members, so it's boxed
/// and linked in place by [`StdSequence::new`], and must not move after.
struct StdSequence {
    header: std_video::StdVideoAV1SequenceHeader,
    color: std_video::StdVideoAV1ColorConfig,
    timing: std_video::StdVideoAV1TimingInfo,
    points: [StdOperatingPointInfo; 1],
}

impl StdSequence {
    /// `seq` as the headers take it, with its first operating point.
    fn new(seq: &SequenceHeader) -> Box<Self> {
        let mut f = std_video::StdVideoAV1SequenceHeaderFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        };
        f.set_still_picture(seq.still_picture.into());
        f.set_reduced_still_picture_header(seq.reduced_still_picture_header.into());
        f.set_use_128x128_superblock(seq.use_128x128_superblock.into());
        f.set_enable_filter_intra(seq.enable_filter_intra.into());
        f.set_enable_intra_edge_filter(seq.enable_intra_edge_filter.into());
        f.set_enable_interintra_compound(seq.enable_interintra_compound.into());
        f.set_enable_masked_compound(seq.enable_masked_compound.into());
        f.set_enable_warped_motion(seq.enable_warped_motion.into());
        f.set_enable_dual_filter(seq.enable_dual_filter.into());
        f.set_enable_order_hint(seq.enable_order_hint.into());
        f.set_enable_jnt_comp(seq.enable_jnt_comp.into());
        f.set_enable_ref_frame_mvs(seq.enable_ref_frame_mvs.into());
        f.set_frame_id_numbers_present_flag(seq.frame_id_numbers_present.into());
        f.set_enable_superres(seq.enable_superres.into());
        f.set_enable_cdef(seq.enable_cdef.into());
        f.set_enable_restoration(seq.enable_restoration.into());
        f.set_film_grain_params_present(seq.film_grain_params_present.into());
        f.set_timing_info_present_flag(seq.timing_info.is_some().into());
        f.set_initial_display_delay_present_flag(seq.initial_display_delay_present.into());
        let mut s = Box::new(Self {
            header: std_video::StdVideoAV1SequenceHeader {
                flags: f,
                seq_profile: u32::from(seq.seq_profile),
                frame_width_bits_minus_1: seq.frame_width_bits_minus_1,
                frame_height_bits_minus_1: seq.frame_height_bits_minus_1,
                max_frame_width_minus_1: seq.max_frame_width_minus_1,
                max_frame_height_minus_1: seq.max_frame_height_minus_1,
                delta_frame_id_length_minus_2: seq.delta_frame_id_length_minus_2,
                additional_frame_id_length_minus_1: seq.additional_frame_id_length_minus_1,
                order_hint_bits_minus_1: seq.order_hint_bits_minus_1,
                seq_force_integer_mv: seq.seq_force_integer_mv,
                seq_force_screen_content_tools: seq.seq_force_screen_content_tools,
                reserved1: [0; 5],
                pColorConfig: ptr::null(),
                pTimingInfo: ptr::null(),
            },
            color: color(seq),
            timing: timing(seq),
            points: [operating_point(seq)],
        });
        s.header.pColorConfig = &s.color;
        if seq.timing_info.is_some() {
            s.header.pTimingInfo = &s.timing;
        }
        s
    }
}

/// `color_config( )` as the headers take it.
fn color(seq: &SequenceHeader) -> std_video::StdVideoAV1ColorConfig {
    let c = &seq.color_config;
    let mut f = std_video::StdVideoAV1ColorConfigFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_mono_chrome(c.mono_chrome.into());
    f.set_color_range(c.color_range.into());
    f.set_separate_uv_delta_q(c.separate_uv_delta_q.into());
    f.set_color_description_present_flag(c.color_description_present.into());
    std_video::StdVideoAV1ColorConfig {
        flags: f,
        BitDepth: c.bit_depth(),
        subsampling_x: c.subsampling_x.into(),
        subsampling_y: c.subsampling_y.into(),
        reserved1: 0,
        color_primaries: c.color_primaries.into(),
        transfer_characteristics: c.transfer_characteristics.into(),
        matrix_coefficients: c.matrix_coefficients.into(),
        chroma_sample_position: c.chroma_sample_position.into(),
    }
}

/// `timing_info( )` as the headers take it, zero where there's none.
fn timing(seq: &SequenceHeader) -> std_video::StdVideoAV1TimingInfo {
    let mut f = std_video::StdVideoAV1TimingInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    let t = seq.timing_info;
    f.set_equal_picture_interval(t.is_some_and(|t| t.equal_picture_interval).into());
    std_video::StdVideoAV1TimingInfo {
        flags: f,
        num_units_in_display_tick: t.map_or(0, |t| t.num_units_in_display_tick),
        time_scale: t.map_or(0, |t| t.time_scale),
        num_ticks_per_picture_minus_1: t.map_or(0, |t| t.num_ticks_per_picture_minus_1),
    }
}

/// The first operating point: all layers, its level and tier, no decoder model or display
/// delay.
fn operating_point(seq: &SequenceHeader) -> StdOperatingPointInfo {
    let point = seq.operating_points.first();
    StdOperatingPointInfo {
        operating_point_idc: point.map_or(0, |p| p.operating_point_idc),
        seq_level_idx: point.map_or(0, |p| p.seq_level_idx),
        seq_tier: point.map_or(0, |p| p.seq_tier),
        ..Default::default()
    }
}

impl Encoder<'_> {
    /// Creates the session parameters holding the planned sequence header at the planned
    /// quality level, then reads back the header as the driver encodes it and checks it.
    pub(super) fn create_av1_parameters(&mut self) -> Result<(), EncodeError> {
        let sequence = StdSequence::new(&sequence_header(&self.plan));
        let mut av1 = SessionParametersCreateInfo::new(&sequence.header, &sequence.points);
        let quality = vk::VideoEncodeQualityLevelInfoKHR::default()
            .quality_level(self.plan.settings.quality_level);
        av1.p_next = ptr::from_ref(&quality).cast();
        let info = vk::VideoSessionParametersCreateInfoKHR {
            p_next: ptr::from_ref(&av1).cast(),
            video_session: self.session,
            ..Default::default()
        };
        let create = self.video.fp().create_video_session_parameters_khr;
        let mut parameters = vk::VideoSessionParametersKHR::null();
        // SAFETY: the session is this device's AV1 encode session, so the AV1 encode parameters
        // structure is the one to chain, with a sequence header whose film grain flag is clear
        // (VUID-VkVideoEncodeAV1SessionParametersCreateInfoKHR-pStdSequenceHeader-10288) and one
        // operating point, no more than the driver takes (the plan checked). The quality level
        // is below the driver's count. Every pointer the header holds is into `sequence`, boxed
        // and alive until the call returns, as are `av1` and `quality`. No template, no
        // allocator.
        let result = unsafe { create(self.device.handle(), &info, ptr::null(), &mut parameters) };
        check(result, "vkCreateVideoSessionParametersKHR")?;
        self.parameters = parameters;
        self.own(Owned::Parameters(parameters));
        let info = vk::VideoEncodeSessionParametersGetInfoKHR::default()
            .video_session_parameters(self.parameters);
        let mut feedback = vk::VideoEncodeSessionParametersFeedbackInfoKHR::default();
        // AV1's parameters hold the one sequence header, so neither structure chains a codec's.
        let data = self.encoded_parameters(&info, &mut feedback)?;
        let (header, changed) = check_sequence_header(&data, &self.plan, &Limits::default())?;
        self.header = header;
        self.overridden = changed || feedback.has_overrides == vk::TRUE;
        Ok(())
    }
}
