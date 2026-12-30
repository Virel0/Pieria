//! A picture that repeats another, for a frame inferred for a gap in `frame_num`.
//!
//! The frame needs the samples of the picture that stands in for it on a surface of its own: NVDEC
//! fails a picture whose stored frames name one surface several times
//! (`docs/observations/nvdec-h264-h265-decode.md`). It has no call that copies a surface, so it
//! decodes one P picture with every macroblock skipped, which predicts each from the same place in
//! its only reference (ITU-T H.264 clause 8.4.1.1) and filters nothing.

use pieria_gpu::decode::Job;
use pieria_headers::h264::{PicOrderCntType, Sps};

use super::parameters;
use crate::Error;
use crate::ffi::cuvid::{H264_DPB, H264DpbEntry, H264PicParams};
use crate::nvdec::units::Places;

/// The picture's place in the order pictures are shown, twice the one of `frame_num` 1.
const ORDER: [i32; 2] = [2, 2];

/// The parameters and data of a picture that repeats the one in slot `from`, in the sequence of
/// `job`. Its slice refers to a picture parameter set with CAVLC, one reference, no weights and the
/// deblocking filter's control, and the parameters say the same.
pub(super) fn unchanged(
    job: &Job,
    from: u8,
    places: &Places,
) -> Result<(H264PicParams, Vec<u8>), Error> {
    let mut dpb = [H264DpbEntry::UNUSED; H264_DPB];
    let surface = places
        .of(from)
        .ok_or(Error::Driver("a picture to repeat that no surface holds"))?;
    if let Some(entry) = dpb.first_mut() {
        *entry = H264DpbEntry {
            pic_idx: i32::from(surface),
            frame_idx: 0,
            is_long_term: 0,
            not_existing: 0,
            used_for_reference: 3,
            field_order_cnt: [0, 0],
        };
    }
    let p = H264PicParams {
        pic_order_present_flag: 0,
        num_ref_idx_l0_active_minus1: 0,
        num_ref_idx_l1_active_minus1: 0,
        entropy_coding_mode_flag: 0,
        weighted_pred_flag: 0,
        weighted_bipred_idc: 0,
        pic_init_qp_minus26: 0,
        pic_init_qs_minus26: 0,
        chroma_qp_index_offset: 0,
        second_chroma_qp_index_offset: 0,
        deblocking_filter_control_present_flag: 1,
        redundant_pic_cnt_present_flag: 0,
        transform_8x8_mode_flag: 0,
        constrained_intra_pred_flag: 0,
        ref_pic_flag: 1,
        frame_num: 1,
        curr_field_order_cnt: ORDER,
        dpb,
        ..parameters(job, places)?
    };
    let [w, h] = job.format.coded_extent.map(|s| s.div_ceil(16));
    Ok((p, slice(&job.sps, w * h)))
}

/// The slice of `macroblocks` skipped ones, after its start code (clauses 7.3.3 and 7.3.4).
fn slice(sps: &Sps, macroblocks: u32) -> Vec<u8> {
    let mut bits = Bits(1);
    bits.ue(0); // first_mb_in_slice
    bits.ue(5); // slice_type: P, as all of the picture's
    bits.ue(0); // pic_parameter_set_id
    bits.put(1, u32::from(sps.log2_max_frame_num_minus4) + 4); // frame_num
    if !sps.frame_mbs_only {
        bits.put(0, 1); // field_pic_flag
    }
    match &sps.pic_order_cnt {
        PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4: more,
        } => bits.put(2, u32::from(*more) + 4),
        PicOrderCntType::Cycle {
            delta_pic_order_always_zero: false,
            ..
        } => bits.ue(0), // delta_pic_order_cnt[0]
        PicOrderCntType::Cycle { .. } | PicOrderCntType::FrameNum => {}
    }
    bits.put(0, 1); // num_ref_idx_active_override_flag
    bits.put(0, 1); // ref_pic_list_modification_flag_l0
    bits.put(0, 1); // adaptive_ref_pic_marking_mode_flag
    bits.ue(0); // slice_qp_delta
    bits.ue(1); // disable_deblocking_filter_idc
    bits.ue(macroblocks); // mb_skip_run
    bits.unit()
}

/// The bits of a NAL unit, at most 127, after a first one that marks where they start.
struct Bits(u128);

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.0 = self.0 << count | u128::from(value);
    }

    /// An unsigned Exp-Golomb code (clause 9.1).
    fn ue(&mut self, value: u32) {
        let coded = value.saturating_add(1);
        self.put(coded, 2 * coded.ilog2() + 1);
    }

    /// The unit with a start code and its header, that of a slice other pictures refer to, its
    /// trailing bits, and what keeps start codes out of it (clause 7.4.1).
    fn unit(mut self) -> Vec<u8> {
        self.put(1, 1);
        while !self.0.ilog2().is_multiple_of(8) {
            self.put(0, 1);
        }
        let mut unit = vec![0, 0, 1, 0x61];
        let mut zeros = 0;
        for byte in (0..self.0.ilog2() / 8).rev() {
            let [byte, ..] = (self.0 >> (8 * byte)).to_le_bytes();
            if zeros == 2 && byte <= 3 {
                unit.push(3);
                zeros = 0;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            unit.push(byte);
        }
        unit
    }
}

#[cfg(test)]
mod tests;
