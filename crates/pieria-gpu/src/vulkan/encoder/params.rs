//! The session parameters: H.264's sequence and picture parameter sets given to the driver
//! through the Vulkan video headers' structures (`StdVideoH264SequenceParameterSet` and
//! `StdVideoH264PictureParameterSet`), or H.265's three (`super::h265`), or AV1's sequence
//! header (`super::av1`), then read back as the driver encodes them with
//! `vkGetEncodedVideoSessionParametersKHR`.

use std::ffi::c_void;
use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

use super::h265::StdSets;
use super::session::check;
use super::{Encoder, Owned};
use crate::encode::{EncodeError, Plan, h265_parameter_sets, parameter_sets};

/// The most bytes Pieria reads of the encoded parameter sets; an SPS and a PPS take well under
/// a hundred.
const MAX_PARAMETER_BYTES: usize = 64 * 1024;

/// The bits of a flags structure with every flag clear.
pub(super) fn clear<const N: usize>() -> std_video::__BindgenBitfieldUnit<[u8; N]> {
    std_video::__BindgenBitfieldUnit::new([0; N])
}

fn sps_flags() -> std_video::StdVideoH264SpsFlags {
    std_video::StdVideoH264SpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: 0,
    }
}

fn vui_flags() -> std_video::StdVideoH264SpsVuiFlags {
    std_video::StdVideoH264SpsVuiFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: 0,
    }
}

fn pps_flags() -> std_video::StdVideoH264PpsFlags {
    std_video::StdVideoH264PpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    }
}

/// The VUI: the frame rate as timing information (`time_scale` counts half frames, as H.264's
/// frame-rate formula has it, E.2.1), and a bitstream restriction saying pictures come out in
/// the order they're decoded, so a player shows each without waiting for more.
fn vui(plan: &Plan) -> std_video::StdVideoH264SequenceParameterSetVui {
    let [num, den] = plan.settings.frame_rate;
    let mut flags = vui_flags();
    flags.set_timing_info_present_flag(1);
    flags.set_fixed_frame_rate_flag(1);
    flags.set_bitstream_restriction_flag(1);
    let shape = plan.settings.sample_aspect_ratio;
    flags.set_aspect_ratio_info_present_flag(u32::from(shape.is_some()));
    let [sar_width, sar_height] = shape.unwrap_or_default();
    std_video::StdVideoH264SequenceParameterSetVui {
        flags,
        aspect_ratio_idc: match shape {
            Some(_) => {
                std_video::StdVideoH264AspectRatioIdc_STD_VIDEO_H264_ASPECT_RATIO_IDC_EXTENDED_SAR
            }
            None => {
                std_video::StdVideoH264AspectRatioIdc_STD_VIDEO_H264_ASPECT_RATIO_IDC_UNSPECIFIED
            }
        },
        sar_width,
        sar_height,
        // Unspecified video format, colours as unspecified: written only with
        // video_signal_type_present_flag, which isn't set.
        video_format: 5,
        colour_primaries: 2,
        transfer_characteristics: 2,
        matrix_coefficients: 2,
        num_units_in_tick: den,
        time_scale: num.saturating_mul(2),
        max_num_reorder_frames: 0,
        max_dec_frame_buffering: 1,
        chroma_sample_loc_type_top_field: 0,
        chroma_sample_loc_type_bottom_field: 0,
        reserved1: 0,
        pHrdParameters: ptr::null(),
    }
}

/// The sequence parameter set: High profile, 4:2:0 at 8 bits, frames only, one reference
/// frame, picture order count type 0, the coded size in macroblocks cropped to the picture
/// (crop units of two samples each way for 4:2:0 frames, table 6-1 and clause 7.4.2.1.1), and
/// `vui`, which must outlive its use.
fn sps(
    plan: &Plan,
    vui: &std_video::StdVideoH264SequenceParameterSetVui,
) -> std_video::StdVideoH264SequenceParameterSet {
    let [coded_w, coded_h] = plan.coded_extent;
    let crop_right = (coded_w - plan.settings.width) / 2;
    let crop_bottom = (coded_h - plan.settings.height) / 2;
    let mut flags = sps_flags();
    flags.set_frame_mbs_only_flag(1);
    flags.set_direct_8x8_inference_flag(1);
    flags.set_vui_parameters_present_flag(1);
    flags.set_frame_cropping_flag(u32::from(crop_right != 0 || crop_bottom != 0));
    std_video::StdVideoH264SequenceParameterSet {
        flags,
        profile_idc: std_video::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH,
        level_idc: plan.level.std,
        chroma_format_idc:
            std_video::StdVideoH264ChromaFormatIdc_STD_VIDEO_H264_CHROMA_FORMAT_IDC_420,
        seq_parameter_set_id: 0,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
        log2_max_frame_num_minus4: plan.log2_max_frame_num - 4,
        pic_order_cnt_type: std_video::StdVideoH264PocType_STD_VIDEO_H264_POC_TYPE_0,
        offset_for_non_ref_pic: 0,
        offset_for_top_to_bottom_field: 0,
        log2_max_pic_order_cnt_lsb_minus4: plan.log2_max_poc_lsb - 4,
        num_ref_frames_in_pic_order_cnt_cycle: 0,
        max_num_ref_frames: 1,
        reserved1: 0,
        pic_width_in_mbs_minus1: coded_w / 16 - 1,
        pic_height_in_map_units_minus1: coded_h / 16 - 1,
        frame_crop_left_offset: 0,
        frame_crop_right_offset: crop_right,
        frame_crop_top_offset: 0,
        frame_crop_bottom_offset: crop_bottom,
        reserved2: 0,
        pOffsetForRefFrame: ptr::null(),
        pScalingLists: ptr::null(),
        pSequenceParameterSetVui: vui,
    }
}

/// The picture parameter set: CABAC and 8x8 transforms, as High profile allows, one reference
/// in list 0 by default, no weighted prediction, QP 26 to start from.
fn pps() -> std_video::StdVideoH264PictureParameterSet {
    let mut flags = pps_flags();
    flags.set_entropy_coding_mode_flag(1);
    flags.set_transform_8x8_mode_flag(1);
    flags.set_deblocking_filter_control_present_flag(1);
    std_video::StdVideoH264PictureParameterSet {
        flags,
        seq_parameter_set_id: 0,
        pic_parameter_set_id: 0,
        num_ref_idx_l0_default_active_minus1: 0,
        num_ref_idx_l1_default_active_minus1: 0,
        weighted_bipred_idc:
            std_video::StdVideoH264WeightedBipredIdc_STD_VIDEO_H264_WEIGHTED_BIPRED_IDC_DEFAULT,
        pic_init_qp_minus26: 0,
        pic_init_qs_minus26: 0,
        chroma_qp_index_offset: 0,
        second_chroma_qp_index_offset: 0,
        pScalingLists: ptr::null(),
    }
}

impl Encoder<'_> {
    /// Creates the session parameters at the planned quality level and reads back the
    /// parameter sets as the driver encodes them.
    pub(super) fn create_parameters(&mut self) -> Result<(), EncodeError> {
        if self.plan.codec.is_hevc() {
            return self.create_h265_parameters();
        }
        if self.plan.codec.is_av1() {
            return self.create_av1_parameters();
        }
        let vui = vui(&self.plan);
        let sps = [sps(&self.plan, &vui)];
        let pps = [pps()];
        let add = vk::VideoEncodeH264SessionParametersAddInfoKHR::default()
            .std_sp_ss(&sps)
            .std_pp_ss(&pps);
        let mut h264 = vk::VideoEncodeH264SessionParametersCreateInfoKHR::default()
            .max_std_sps_count(1)
            .max_std_pps_count(1)
            .parameters_add_info(&add);
        let mut quality = vk::VideoEncodeQualityLevelInfoKHR::default()
            .quality_level(self.plan.settings.quality_level);
        let info = vk::VideoSessionParametersCreateInfoKHR::default()
            .video_session(self.session)
            .push_next(&mut h264)
            .push_next(&mut quality);
        let create = self.video.fp().create_video_session_parameters_khr;
        let mut parameters = vk::VideoSessionParametersKHR::null();
        // SAFETY: the session is this device's H.264 encode session, so the H.264 encode
        // parameters structure is the one to chain (VUID-VkVideoSessionParametersCreateInfoKHR-
        // videoSession-07210), with one SPS and one PPS, IDs 0, within the counts given. The
        // quality level is below the driver's maxQualityLevels (the plan checked), as
        // VUID-VkVideoEncodeQualityLevelInfoKHR-qualityLevel-08311 requires. The SPS points to
        // `vui`, and every structure lives until the call returns. No template, no allocator.
        let result = unsafe { create(self.device.handle(), &info, ptr::null(), &mut parameters) };
        check(result, "vkCreateVideoSessionParametersKHR")?;
        self.parameters = parameters;
        self.own(Owned::Parameters(parameters));
        self.read_parameter_sets()
    }

    /// As [`Encoder::create_parameters`], for H.265.
    fn create_h265_parameters(&mut self) -> Result<(), EncodeError> {
        let sets = StdSets::new(&self.plan);
        let add = vk::VideoEncodeH265SessionParametersAddInfoKHR::default()
            .std_vp_ss(std::slice::from_ref(&sets.vps))
            .std_sp_ss(std::slice::from_ref(&sets.sps))
            .std_pp_ss(std::slice::from_ref(&sets.pps));
        let mut h265 = vk::VideoEncodeH265SessionParametersCreateInfoKHR::default()
            .max_std_vps_count(1)
            .max_std_sps_count(1)
            .max_std_pps_count(1)
            .parameters_add_info(&add);
        let mut quality = vk::VideoEncodeQualityLevelInfoKHR::default()
            .quality_level(self.plan.settings.quality_level);
        let info = vk::VideoSessionParametersCreateInfoKHR::default()
            .video_session(self.session)
            .push_next(&mut h265)
            .push_next(&mut quality);
        let create = self.video.fp().create_video_session_parameters_khr;
        let mut parameters = vk::VideoSessionParametersKHR::null();
        // SAFETY: the session is this device's H.265 encode session, so the H.265 encode
        // parameters structure is the one to chain, with one VPS, SPS and PPS, IDs 0, within the
        // counts given; the SPS names the VPS and the PPS both. The quality level is below the
        // driver's count (the plan checked). Every pointer the sets hold is into `sets`, boxed
        // and alive until the call returns. No template, no allocator.
        let result = unsafe { create(self.device.handle(), &info, ptr::null(), &mut parameters) };
        check(result, "vkCreateVideoSessionParametersKHR")?;
        self.parameters = parameters;
        self.own(Owned::Parameters(parameters));
        self.read_h265_parameter_sets()
    }

    /// Reads the VPS, SPS and PPS as the driver encodes them, and checks them.
    fn read_h265_parameter_sets(&mut self) -> Result<(), EncodeError> {
        let mut h265 = vk::VideoEncodeH265SessionParametersGetInfoKHR::default()
            .write_std_vps(true)
            .write_std_sps(true)
            .write_std_pps(true);
        let info = vk::VideoEncodeSessionParametersGetInfoKHR::default()
            .video_session_parameters(self.parameters)
            .push_next(&mut h265);
        let mut h265_feedback = vk::VideoEncodeH265SessionParametersFeedbackInfoKHR::default();
        let mut feedback = vk::VideoEncodeSessionParametersFeedbackInfoKHR {
            p_next: ptr::from_mut(&mut h265_feedback).cast::<c_void>(),
            ..Default::default()
        };
        let data = self.encoded_parameters(&info, &mut feedback)?;
        // Block sizes and tools the driver changed fail here; any other change is noted.
        self.header = h265_parameter_sets(&data, &self.plan)?;
        self.overridden = feedback.has_overrides == vk::TRUE
            || h265_feedback.has_std_vps_overrides == vk::TRUE
            || h265_feedback.has_std_sps_overrides == vk::TRUE
            || h265_feedback.has_std_pps_overrides == vk::TRUE;
        Ok(())
    }

    /// The parameter sets `info` names, as the driver encodes them, its feedback in `feedback`.
    pub(super) fn encoded_parameters(
        &self,
        info: &vk::VideoEncodeSessionParametersGetInfoKHR<'_>,
        feedback: &mut vk::VideoEncodeSessionParametersFeedbackInfoKHR<'_>,
    ) -> Result<Vec<u8>, EncodeError> {
        let get = self.encode.fp().get_encoded_video_session_parameters_khr;
        let device = self.device.handle();
        let mut size = 0usize;
        // SAFETY: parameters of this device's encode session holding the sets `info` names
        // (IDs 0), with the codec's get and feedback structures chained (AV1 has none, its
        // parameters holding one sequence header); a null data pointer asks for the size alone.
        let result = unsafe { get(device, info, feedback, &mut size, ptr::null_mut()) };
        check(result, "vkGetEncodedVideoSessionParametersKHR")?;
        if size == 0 || size > MAX_PARAMETER_BYTES {
            return Err(EncodeError::Output("parameter sets of an unlikely size"));
        }
        let mut data = vec![0u8; size];
        // SAFETY: as above, with `data` holding `size` bytes for the driver to write.
        let result = unsafe {
            get(
                device,
                info,
                feedback,
                &mut size,
                data.as_mut_ptr().cast::<c_void>(),
            )
        };
        check(result, "vkGetEncodedVideoSessionParametersKHR")?;
        data.truncate(size);
        Ok(data)
    }

    /// Reads the SPS and PPS as the driver encodes them, and checks them.
    fn read_parameter_sets(&mut self) -> Result<(), EncodeError> {
        let mut h264 = vk::VideoEncodeH264SessionParametersGetInfoKHR::default()
            .write_std_sps(true)
            .write_std_pps(true);
        let info = vk::VideoEncodeSessionParametersGetInfoKHR::default()
            .video_session_parameters(self.parameters)
            .push_next(&mut h264);
        let mut h264_feedback = vk::VideoEncodeH264SessionParametersFeedbackInfoKHR::default();
        let mut feedback = vk::VideoEncodeSessionParametersFeedbackInfoKHR {
            p_next: ptr::from_mut(&mut h264_feedback).cast::<c_void>(),
            ..Default::default()
        };
        let data = self.encoded_parameters(&info, &mut feedback)?;
        let sets = parameter_sets(&data, &self.plan.settings)?;
        self.header = sets.bytes.clone();
        self.parameter_sets = Some(sets);
        self.overridden = feedback.has_overrides == vk::TRUE
            || h264_feedback.has_std_sps_overrides == vk::TRUE
            || h264_feedback.has_std_pps_overrides == vk::TRUE;
        Ok(())
    }
}
