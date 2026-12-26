//! H.264's VA-API buffers for one picture, built from the front end's [`Job`] as plain values:
//! the picture parameters, the scaling lists and each slice's parameters. Nothing here calls
//! libva, so all of it is tested and fuzzed without a GPU; every index and size a buffer carries
//! is checked here against the job before it can reach a driver.

use pieria_gpu::decode::{Job, ReferenceInfo, Slice};
use pieria_headers::h264::{PicOrderCntType, PredWeight, PredWeightTable, ScalingLists, SliceKind};

use std::mem::size_of;

use pieria_core::Limits;

use crate::error::{DecodeError, unsupported};
use crate::ffi::SLICE_DATA_FLAG_ALL;
use crate::ffi::h264::{
    IqMatrixBuffer, PICTURE_LONG_TERM, PICTURE_NON_EXISTING, PICTURE_SHORT_TERM, Picture,
    PictureParameterBuffer, SliceParameterBuffer,
};
use crate::slices::nal_ranges;

/// The zig-zag scan of a 4x4 block, as raster positions (ITU-T H.264 table 8-13 and figure
/// 8-8): scaling lists are coded in this order, and VA-API takes them in raster order.
const ZIGZAG_4X4: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// The zig-zag scan of an 8x8 block, as raster positions (table 8-14).
const ZIGZAG_8X8: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// The most entries of `ReferenceFrames` and of each slice's lists.
const MOST_REFERENCES: usize = 16;
const MOST_LIST: usize = 32;

/// The buffers that decode one H.264 picture.
#[derive(Debug, Clone)]
pub(crate) struct Buffers {
    pub(crate) picture: PictureParameterBuffer,
    pub(crate) iq: IqMatrixBuffer,
    pub(crate) slices: Vec<SliceParameterBuffer>,
}

/// The buffers for `job`, where slot `s` is the surface `surfaces[s]` and `filled[s]` says a
/// frame inferred for a gap in slot `s` was filled from an earlier picture; a slice with no slice
/// data is left out, so there may be none. Refused where the job names a slot without a surface,
/// or its slices don't fit its bitstream; a [`DecodeError::Limit`] where its slice parameters
/// would pass `limits`' largest allocation.
pub(crate) fn buffers(
    job: &Job,
    surfaces: &[u32],
    filled: &[bool],
    limits: &Limits,
) -> Result<Buffers, DecodeError> {
    let bytes = (job.slices.len() as u64).saturating_mul(size_of::<SliceParameterBuffer>() as u64);
    limits.allocation(bytes, 0)?;
    let surface = |slot: u8| {
        surfaces
            .get(usize::from(slot))
            .copied()
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    };
    let target = surface(job.slot)?;
    if job.references.len() > MOST_REFERENCES || job.slices.len() != job.slice_offsets.len() {
        return Err(DecodeError::Internal(
            "a picture's references or slices out of shape",
        ));
    }
    let mut references = Vec::with_capacity(job.references.len());
    for r in &job.references {
        let filled = filled.get(usize::from(r.slot)) == Some(&true);
        references.push(reference(surface(r.slot)?, &r.info, filled));
    }
    let picture = picture_parameters(job, target, &references);
    // Where a list names no picture, as after a loss, the first reference stands in, else the
    // picture itself: the driver is never handed an entry with no surface to read.
    let stand_in = references.first().copied().unwrap_or(Picture {
        flags: 0,
        ..picture.curr_pic
    });
    let ranges = nal_ranges(&job.slice_offsets, job.bitstream.len())?;
    let mut slices = Vec::with_capacity(job.slices.len());
    // A slice whose header leaves no slice data, as only a damaged stream has, is left out.
    let kept = job
        .slices
        .iter()
        .zip(ranges)
        .filter(|(s, (_, size))| s.header.header_bits < u64::from(*size) * 8);
    for (slice, (offset, size)) in kept {
        let mut params = slice_parameters(slice, offset, size)?;
        let entry = |e: &Option<pieria_headers::h264::ListEntry>| -> Result<Picture, DecodeError> {
            let Some(e) = e else { return Ok(stand_in) };
            let id = surface(e.slot)?;
            Ok(references
                .iter()
                .find(|r| r.picture_id == id)
                .copied()
                .unwrap_or(stand_in))
        };
        for (to, from) in params.ref_pic_list0.iter_mut().zip(&slice.lists.l0) {
            *to = entry(from)?;
        }
        for (to, from) in params.ref_pic_list1.iter_mut().zip(&slice.lists.l1) {
            *to = entry(from)?;
        }
        slices.push(params);
    }
    Ok(Buffers {
        picture,
        iq: iq_matrix(&job.pps.scaling_lists(&job.sps)),
        slices,
    })
}

/// A stored frame as `VAPictureH264` describes it.
fn reference(surface: u32, info: &ReferenceInfo, filled: bool) -> Picture {
    let mut flags = if info.long_term {
        PICTURE_LONG_TERM
    } else {
        PICTURE_SHORT_TERM
    };
    if info.non_existing && !filled {
        flags |= PICTURE_NON_EXISTING;
    }
    Picture {
        picture_id: surface,
        frame_idx: u32::from(info.frame_num),
        flags,
        top_field_order_cnt: info.order[0],
        bottom_field_order_cnt: info.order[1],
        va_reserved: [0; 4],
    }
}

fn picture_parameters(job: &Job, target: u32, references: &[Picture]) -> PictureParameterBuffer {
    let (sps, pps, p) = (&job.sps, &job.pps, &job.picture);
    let mut reference_frames = [Picture::INVALID; MOST_REFERENCES];
    for (to, from) in reference_frames.iter_mut().zip(references) {
        *to = *from;
    }
    let bit = |on: bool, at: u32| u32::from(on) << at;
    let seq_fields = u32::from(sps.chroma_format_idc & 3)
        | bit(sps.separate_colour_plane, 2)
        | bit(sps.gaps_in_frame_num_allowed, 3)
        | bit(sps.frame_mbs_only, 4)
        | bit(sps.mb_adaptive_frame_field, 5)
        | bit(sps.direct_8x8_inference, 6)
        // MinLumaBiPredSize8x8 (A.3.3.2): Main and High profiles at level 3.1 and above.
        | bit(sps.level_idc >= 31, 7)
        | u32::from(sps.log2_max_frame_num_minus4 & 0xf) << 8
        | u32::from(sps.pic_order_cnt.idc() & 3) << 12
        | order_fields(&sps.pic_order_cnt);
    let pic_fields = bit(pps.entropy_coding_mode, 0)
        | bit(pps.weighted_pred, 1)
        | u32::from(pps.weighted_bipred_idc & 3) << 2
        | bit(pps.transform_8x8_mode, 4)
        | bit(pps.constrained_intra_pred, 6)
        | bit(pps.bottom_field_pic_order_in_frame_present, 7)
        | bit(pps.deblocking_filter_control_present, 8)
        | bit(pps.redundant_pic_cnt_present, 9)
        | bit(p.reference, 10);
    let [width, height] = job.format.coded_extent;
    PictureParameterBuffer {
        curr_pic: Picture {
            picture_id: target,
            frame_idx: u32::from(p.frame_num),
            flags: 0,
            top_field_order_cnt: p.order[0],
            bottom_field_order_cnt: p.order[1],
            va_reserved: [0; 4],
        },
        reference_frames,
        picture_width_in_mbs_minus1: mbs_minus1(width),
        picture_height_in_mbs_minus1: mbs_minus1(height),
        bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
        bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
        num_ref_frames: sps.max_num_ref_frames,
        seq_fields,
        num_slice_groups_minus1: 0,
        slice_group_map_type: 0,
        slice_group_change_rate_minus1: 0,
        pic_init_qp_minus26: pps.pic_init_qp_minus26,
        pic_init_qs_minus26: pps.pic_init_qs_minus26,
        chroma_qp_index_offset: pps.chroma_qp_index_offset,
        second_chroma_qp_index_offset: pps.second_chroma_qp_index_offset,
        pic_fields,
        frame_num: p.frame_num,
        va_reserved: [0; 8],
    }
}

/// `log2_max_pic_order_cnt_lsb_minus4` and `delta_pic_order_always_zero_flag` in their places in
/// `seq_fields`.
fn order_fields(order: &PicOrderCntType) -> u32 {
    match order {
        PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4,
        } => u32::from(log2_max_pic_order_cnt_lsb_minus4 & 0xf) << 14,
        PicOrderCntType::Cycle {
            delta_pic_order_always_zero,
            ..
        } => u32::from(*delta_pic_order_always_zero) << 18,
        PicOrderCntType::FrameNum => 0,
    }
}

/// A size in samples, a whole number of macroblocks, as macroblocks less one.
fn mbs_minus1(samples: u32) -> u16 {
    u16::try_from((samples / 16).saturating_sub(1)).unwrap_or(u16::MAX)
}

/// The scaling lists in raster order: the six 4x4 lists and the two luma 8x8 lists (intra,
/// inter), which are all 4:2:0 uses.
fn iq_matrix(lists: &ScalingLists) -> IqMatrixBuffer {
    let mut iq = IqMatrixBuffer {
        scaling_list_4x4: [[0; 16]; 6],
        scaling_list_8x8: [[0; 64]; 2],
        va_reserved: [0; 4],
    };
    for (to, from) in iq.scaling_list_4x4.iter_mut().zip(&lists.list_4x4) {
        for (&value, &at) in from.iter().zip(&ZIGZAG_4X4) {
            if let Some(entry) = to.get_mut(at) {
                *entry = value;
            }
        }
    }
    for (to, from) in iq.scaling_list_8x8.iter_mut().zip(&lists.list_8x8) {
        for (&value, &at) in from.iter().zip(&ZIGZAG_8X8) {
            if let Some(entry) = to.get_mut(at) {
                *entry = value;
            }
        }
    }
    iq
}

/// A slice's parameters, its lists left empty, for the NAL unit at `offset` of `size` bytes in
/// the slice data.
fn slice_parameters(
    slice: &Slice,
    offset: u32,
    size: u32,
) -> Result<SliceParameterBuffer, DecodeError> {
    let h = &slice.header;
    if slice.lists.l0.len() > MOST_LIST || slice.lists.l1.len() > MOST_LIST {
        return Err(DecodeError::Internal("a reference list past 32 entries"));
    }
    let mut params = SliceParameterBuffer {
        slice_data_size: size,
        slice_data_offset: offset,
        slice_data_flag: SLICE_DATA_FLAG_ALL,
        slice_data_bit_offset: u16::try_from(h.header_bits)
            .map_err(|_| DecodeError::Internal("a slice header past 2^16 bits"))?,
        first_mb_in_slice: u16::try_from(h.first_mb_in_slice).map_err(|_| {
            unsupported("a slice starting past macroblock 65,535, more than VA-API can name")
        })?,
        slice_type: h.slice_type % 5,
        direct_spatial_mv_pred_flag: u8::from(h.direct_spatial_mv_pred),
        num_ref_idx_l0_active_minus1: h.num_ref_idx_l0_active_minus1,
        num_ref_idx_l1_active_minus1: h.num_ref_idx_l1_active_minus1,
        cabac_init_idc: h.cabac_init_idc,
        slice_qp_delta: h.slice_qp_delta,
        disable_deblocking_filter_idc: h.disable_deblocking_filter_idc,
        slice_alpha_c0_offset_div2: h.slice_alpha_c0_offset_div2,
        slice_beta_offset_div2: h.slice_beta_offset_div2,
        ..SliceParameterBuffer::EMPTY
    };
    if matches!(h.kind(), SliceKind::I) {
        params.num_ref_idx_l0_active_minus1 = 0;
        params.num_ref_idx_l1_active_minus1 = 0;
    }
    if let Some(table) = &h.pred_weight_table {
        weights(&mut params, table);
    }
    Ok(params)
}

/// Fills in an explicit weight table: every entry, those the slice leaves out with the default
/// weight (2 to the denominator) and no offset.
fn weights(params: &mut SliceParameterBuffer, table: &PredWeightTable) {
    params.luma_log2_weight_denom = table.luma_log2_weight_denom;
    params.chroma_log2_weight_denom = table.chroma_log2_weight_denom;
    let defaults = (
        1i16 << table.luma_log2_weight_denom.min(7),
        1i16 << table.chroma_log2_weight_denom.min(7),
    );
    params.luma_weight_l0_flag = 1;
    params.chroma_weight_l0_flag = 1;
    fill(
        &table.l0,
        defaults,
        (&mut params.luma_weight_l0, &mut params.luma_offset_l0),
        (&mut params.chroma_weight_l0, &mut params.chroma_offset_l0),
    );
    if !table.l1.is_empty() {
        params.luma_weight_l1_flag = 1;
        params.chroma_weight_l1_flag = 1;
        fill(
            &table.l1,
            defaults,
            (&mut params.luma_weight_l1, &mut params.luma_offset_l1),
            (&mut params.chroma_weight_l1, &mut params.chroma_offset_l1),
        );
    }
}

/// One list's weights and offsets, luma then chroma, with `defaults` (luma, chroma) where an
/// entry has none.
fn fill(
    list: &[PredWeight],
    defaults: (i16, i16),
    luma: (&mut [i16; 32], &mut [i16; 32]),
    chroma: (&mut [[i16; 2]; 32], &mut [[i16; 2]; 32]),
) {
    let pair = |p: Option<(i8, i8)>, default| {
        p.map_or((default, 0), |(w, o)| (i16::from(w), i16::from(o)))
    };
    let entries = luma.0.iter_mut().zip(luma.1.iter_mut());
    let chromas = chroma.0.iter_mut().zip(chroma.1.iter_mut());
    for ((w, (lw, lo)), (cw, co)) in list.iter().zip(entries).zip(chromas) {
        (*lw, *lo) = pair(w.luma, defaults.0);
        for c in 0..2 {
            let (weight, offset) = pair(w.chroma.and_then(|p| p.get(c).copied()), defaults.1);
            if let (Some(cw), Some(co)) = (cw.get_mut(c), co.get_mut(c)) {
                (*cw, *co) = (weight, offset);
            }
        }
    }
}

#[cfg(test)]
mod tests;

impl crate::decoder::FrontEnd for pieria_gpu::decode::Stream {
    type Job = Job;

    fn new(limits: &pieria_core::Limits) -> Self {
        Self::new(limits)
    }

    fn push(
        &mut self,
        unit: &[u8],
        steps: &mut Vec<pieria_gpu::decode::Step>,
    ) -> Result<(), DecodeError> {
        Self::push(self, unit, steps).map_err(DecodeError::from)
    }

    fn finish(&mut self, steps: &mut Vec<pieria_gpu::decode::Step>) -> Result<(), DecodeError> {
        Self::finish(self, steps);
        Ok(())
    }

    fn stats(&self) -> pieria_gpu::decode::Stats {
        Self::stats(self)
    }

    fn set_tag(&mut self, tag: Option<u64>) {
        Self::set_tag(self, tag);
    }
}

impl crate::decoder::Picture for Job {
    fn format(&self) -> &pieria_gpu::decode::Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn colour(&self) -> Option<(u8, bool)> {
        let vui = self.sps.vui.as_ref();
        let siting = vui
            .and_then(|v| v.chroma_sample_loc)
            .map_or(0, |(top, _)| top);
        let colour = vui.and_then(|v| v.colour);
        Some((
            u8::try_from(siting).unwrap_or(0),
            colour.is_some_and(|c| c.full_range),
        ))
    }

    /// Baseline streams (without slice groups, which the front end refuses) decode as
    /// Constrained Baseline, Main or High, and Main streams as Main or High, whichever the
    /// driver lists first in that order.
    fn profiles(format: &pieria_gpu::decode::Format) -> Result<&'static [i32], DecodeError> {
        use crate::ffi::profile::{H264_CONSTRAINED_BASELINE, H264_HIGH, H264_MAIN};
        Ok(match format.profile_idc {
            66 => &[H264_CONSTRAINED_BASELINE, H264_MAIN, H264_HIGH],
            77 => &[H264_MAIN, H264_HIGH],
            _ => &[H264_HIGH],
        })
    }

    fn submit(
        &self,
        session: &mut crate::sys::Session,
        filled: &[bool],
    ) -> Result<crate::decoder::Submitted, DecodeError> {
        let b = buffers(self, session.surfaces(), filled, session.limits())?;
        if b.slices.is_empty() {
            return Ok(crate::decoder::Submitted::Dropped);
        }
        let slot = usize::from(self.slot);
        session.decode(slot, &b.picture, Some(&b.iq), &b.slices, &self.bitstream)?;
        Ok(crate::decoder::Submitted::Decoded)
    }
}
