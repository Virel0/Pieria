//! H.264's picture parameters for NVDEC (`CUVIDH264PICPARAMS`), from the front end's [`Job`].

use pieria_core::Limits;
use pieria_gpu::decode::{Format, Job, SlotReference, Stats, Step, Stream};
use pieria_headers::h264::{PicOrderCntType, SliceKind};

use super::units::{Front, Picture, Places, Unit};
use crate::Error;
use crate::ffi::cuvid::{self, H264_DPB, H264DpbEntry, H264PicParams};
use crate::sys::Params;

mod unchanged;

/// The zig-zag scan of a 4x4 block, as raster positions (ITU-T H.264 table 8-13 and figure
/// 8-8): scaling lists are coded in this order, and NVDEC takes them in raster order.
const ZIGZAG_4X4: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// The zig-zag scan of an 8x8 block, as raster positions (table 8-14).
pub(super) const ZIGZAG_8X8: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

impl Front for Stream {
    type Job = Job;

    fn new(limits: &Limits) -> Self {
        Self::new(limits)
    }

    fn push(&mut self, unit: &[u8], steps: &mut Vec<Step>) -> Result<(), Error> {
        Ok(Self::push(self, unit, steps)?)
    }

    fn finish(&mut self, steps: &mut Vec<Step>) -> Result<(), Error> {
        Self::finish(self, steps);
        Ok(())
    }

    fn stats(&self) -> Stats {
        Self::stats(self)
    }

    fn set_tag(&mut self, tag: Option<u64>) {
        Self::set_tag(self, tag);
    }
}

impl Unit for Job {
    const CODEC: (u32, &'static str) = (cuvid::CODEC_H264, "H.264");

    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn data(&self) -> (&[u8], &[u32]) {
        (&self.bitstream, &self.slice_offsets)
    }

    fn picture(&self, places: &Places) -> Result<Picture, Error> {
        Ok(Picture {
            codec: Params::H264(Box::new(parameters(self, places)?)),
            field: None,
            reference: self.picture.reference,
            intra: self.slices.iter().all(|s| s.header.kind() == SliceKind::I),
        })
    }

    fn repeating(&self, from: u8, places: &Places) -> Result<(Picture, Vec<u8>), Error> {
        let (codec, data) = unchanged::unchanged(self, from, places)?;
        let picture = Picture {
            codec: Params::H264(Box::new(codec)),
            field: None,
            reference: true,
            intra: false,
        };
        Ok((picture, data))
    }
}

/// A stored frame. One inferred for a gap in `frame_num` doesn't exist where no picture came before it
/// to stand in for it.
fn entry(r: &SlotReference, places: &Places) -> H264DpbEntry {
    let at = places.of(r.slot);
    H264DpbEntry {
        pic_idx: at.map_or(-1, i32::from),
        frame_idx: i32::from(r.info.frame_num),
        is_long_term: i32::from(r.info.long_term),
        not_existing: i32::from(at.is_none()),
        used_for_reference: 3,
        field_order_cnt: r.info.order,
    }
}

/// Makes the picture that repeats `job`'s own, as for a frame missing after it, without a GPU.
pub(super) fn check_repeating(job: &Job) -> Result<(), Error> {
    let mut places = Places::new();
    places.decoded(job.slot, job.format.slots);
    job.repeating(job.slot, &places).map(|_| ())
}

/// Checks `job` against NVDEC's surfaces and gives its parameters, without a GPU.
pub(crate) fn parameters(job: &Job, places: &Places) -> Result<H264PicParams, Error> {
    let outside = |slot: u8| slot >= job.format.slots;
    if outside(job.slot)
        || job.references.len() > H264_DPB
        || job
            .references
            .iter()
            .any(|r| outside(r.slot) || r.slot == job.slot)
    {
        return Err(Error::Driver("an H.264 picture naming a surface it can't"));
    }
    let (sps, pps, p) = (&*job.sps, &*job.pps, &job.picture);
    let int = |b: bool| i32::from(b);
    let mut dpb = [H264DpbEntry::UNUSED; H264_DPB];
    for (to, r) in dpb.iter_mut().zip(&job.references) {
        *to = entry(r, places);
    }
    let (lsb_bits, always_zero) = match &sps.pic_order_cnt {
        PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4,
        } => (*log2_max_pic_order_cnt_lsb_minus4, false),
        PicOrderCntType::Cycle {
            delta_pic_order_always_zero,
            ..
        } => (0, *delta_pic_order_always_zero),
        PicOrderCntType::FrameNum => (0, false),
    };
    let lists = pps.scaling_lists(sps);
    let [intra, inter, ..] = lists.list_8x8;
    Ok(H264PicParams {
        log2_max_frame_num_minus4: i32::from(sps.log2_max_frame_num_minus4),
        pic_order_cnt_type: i32::from(sps.pic_order_cnt.idc()),
        log2_max_pic_order_cnt_lsb_minus4: i32::from(lsb_bits),
        delta_pic_order_always_zero_flag: int(always_zero),
        frame_mbs_only_flag: int(sps.frame_mbs_only),
        direct_8x8_inference_flag: int(sps.direct_8x8_inference),
        num_ref_frames: i32::from(sps.max_num_ref_frames),
        residual_colour_transform_flag: u8::from(sps.separate_colour_plane),
        bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
        bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
        qpprime_y_zero_transform_bypass_flag: u8::from(sps.qpprime_y_zero_transform_bypass),
        entropy_coding_mode_flag: int(pps.entropy_coding_mode),
        pic_order_present_flag: int(pps.bottom_field_pic_order_in_frame_present),
        num_ref_idx_l0_active_minus1: i32::from(pps.num_ref_idx_l0_default_active_minus1),
        num_ref_idx_l1_active_minus1: i32::from(pps.num_ref_idx_l1_default_active_minus1),
        weighted_pred_flag: int(pps.weighted_pred),
        weighted_bipred_idc: i32::from(pps.weighted_bipred_idc),
        pic_init_qp_minus26: i32::from(pps.pic_init_qp_minus26),
        deblocking_filter_control_present_flag: int(pps.deblocking_filter_control_present),
        redundant_pic_cnt_present_flag: int(pps.redundant_pic_cnt_present),
        transform_8x8_mode_flag: int(pps.transform_8x8_mode),
        // Every picture is a frame (field pictures are refused before).
        mbaff_frame_flag: int(sps.mb_adaptive_frame_field),
        constrained_intra_pred_flag: int(pps.constrained_intra_pred),
        chroma_qp_index_offset: i32::from(pps.chroma_qp_index_offset),
        second_chroma_qp_index_offset: i32::from(pps.second_chroma_qp_index_offset),
        ref_pic_flag: int(p.reference),
        frame_num: i32::from(p.frame_num),
        curr_field_order_cnt: p.order,
        dpb,
        weight_scale_4x4: lists.list_4x4.map(|l| raster(&l, &ZIGZAG_4X4)),
        weight_scale_8x8: [intra, inter].map(|l| raster(&l, &ZIGZAG_8X8)),
        // Slice groups are refused before.
        fmo_aso_enable: 0,
        num_slice_groups_minus1: 0,
        slice_group_map_type: 0,
        pic_init_qs_minus26: pps.pic_init_qs_minus26,
        slice_group_change_rate_minus1: 0,
        fmo: 0,
        reserved: [0; 12],
        extension: [0; 36],
    })
}

/// A scaling list in raster order from the order `scan` it's coded in.
pub(super) fn raster<const N: usize>(coded: &[u8; N], scan: &[usize; N]) -> [u8; N] {
    let mut out = [0; N];
    for (&value, &at) in coded.iter().zip(scan) {
        if let Some(to) = out.get_mut(at) {
            *to = value;
        }
    }
    out
}

#[cfg(test)]
mod tests;
