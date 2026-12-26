//! H.265's VA-API buffers for one picture, built from the front end's [`Job`] as plain values:
//! the picture parameters, the scaling lists and each slice segment's parameters. Nothing here
//! calls libva, so all of it is tested and fuzzed without a GPU; every index and size a buffer
//! carries is checked here against the job before it can reach a driver.

use pieria_gpu::decode::hevc::{Job, Slice};
use pieria_headers::hevc::{ListEntry, PredWeight, ScalingLists, SliceType};

use std::mem::size_of;

use pieria_core::Limits;

use crate::error::DecodeError;
use crate::ffi::SLICE_DATA_FLAG_ALL;
use crate::ffi::hevc::{
    IqMatrixBuffer, NO_REFERENCE, PICTURE_LONG_TERM, Picture, PictureParameterBuffer, RPS_LT_CURR,
    RPS_ST_CURR_AFTER, RPS_ST_CURR_BEFORE, SliceParameterBuffer,
};
use crate::slices::nal_ranges;

mod picture;

/// The most entries of `ReferenceFrames` and of each slice's lists.
const MOST_REFERENCES: usize = 15;

/// The buffers that decode one H.265 picture.
#[derive(Debug, Clone)]
pub(crate) struct Buffers {
    pub(crate) picture: PictureParameterBuffer,
    /// The scaling lists, where the sequence enables them.
    pub(crate) iq: Option<IqMatrixBuffer>,
    pub(crate) slices: Vec<SliceParameterBuffer>,
}

/// The buffers for `job`, where slot `s` is the surface `surfaces[s]`; a segment with no slice data
/// is left out, so there may be none. None where an active list entry has no stored picture to
/// name: the picture is dropped rather than a driver handed an entry indexing nothing. Refused
/// where the job names a slot without a surface, or its segments don't fit its bitstream.
/// A [`DecodeError::Limit`] where its slice parameters would pass `limits`' largest allocation.
pub(crate) fn buffers(
    job: &Job,
    surfaces: &[u32],
    limits: &Limits,
) -> Result<Option<Buffers>, DecodeError> {
    let bytes = (job.slices.len() as u64).saturating_mul(size_of::<SliceParameterBuffer>() as u64);
    limits.allocation(bytes, 0)?;
    let surface = |slot: u8| {
        surfaces
            .get(usize::from(slot))
            .copied()
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    };
    if job.references.len() > MOST_REFERENCES || job.slices.len() != job.slice_offsets.len() {
        return Err(DecodeError::Internal(
            "a picture's references or segments out of shape",
        ));
    }
    let p = &job.picture;
    let mut references = [Picture::INVALID; MOST_REFERENCES];
    for (to, r) in references.iter_mut().zip(&job.references) {
        let mut flags = if r.long_term { PICTURE_LONG_TERM } else { 0 };
        for (list, flag) in [
            (&p.st_curr_before, RPS_ST_CURR_BEFORE),
            (&p.st_curr_after, RPS_ST_CURR_AFTER),
            (&p.lt_curr, RPS_LT_CURR),
        ] {
            if list.contains(&r.slot) {
                flags |= flag;
            }
        }
        *to = Picture {
            picture_id: surface(r.slot)?,
            pic_order_cnt: r.poc,
            flags,
            va_reserved: [0; 4],
        };
    }
    let target = surface(job.slot)?;
    let picture = picture::parameters(job, target, references);
    let ranges = nal_ranges(&job.slice_offsets, job.bitstream.len())?;
    // A segment whose header leaves no slice data, as only a damaged stream has, is left out.
    let kept: Vec<_> = job
        .slices
        .iter()
        .zip(ranges)
        .filter(|(s, (_, size))| s.header.data_offset < u64::from(*size))
        .collect();
    let last = kept.len().saturating_sub(1);
    let mut slices = Vec::with_capacity(kept.len());
    for (i, (slice, (offset, size))) in kept.into_iter().enumerate() {
        let mut params = slice_parameters(slice, offset, size, i == last)?;
        let Some(lists) = lists(job, slice)? else {
            return Ok(None);
        };
        params.ref_pic_list = lists;
        slices.push(params);
    }
    let sps_lists = job.sps.scaling_list_data.unwrap_or(ScalingLists::DEFAULT);
    let iq = job
        .sps
        .scaling_list_enabled
        .then(|| iq_matrix(&job.pps.scaling_list_data.unwrap_or(sps_lists)));
    Ok(Some(Buffers {
        picture,
        iq,
        slices,
    }))
}

/// A segment's lists as indices into `ReferenceFrames` (the order of `job.references`). An
/// entry naming a picture that isn't stored names the stored reference nearest the picture in
/// output order instead, as the front end's current lists do. None where no picture is stored
/// to stand in.
fn lists(job: &Job, slice: &Slice) -> Result<Option<[[u8; MOST_REFERENCES]; 2]>, DecodeError> {
    let poc = i64::from(job.picture.poc);
    let stand_in = job
        .references
        .iter()
        .enumerate()
        .min_by_key(|(_, r)| ((i64::from(r.poc) - poc).abs(), r.poc))
        .map(|(i, _)| i);
    let index = |entry: &Option<ListEntry>| -> Option<u8> {
        let found = entry.and_then(|e| job.references.iter().position(|r| r.slot == e.slot));
        found.or(stand_in).and_then(|i| u8::try_from(i).ok())
    };
    let mut out = [[NO_REFERENCE; MOST_REFERENCES]; 2];
    for (to, from) in out.iter_mut().zip([&slice.lists.l0, &slice.lists.l1]) {
        if from.len() > MOST_REFERENCES {
            return Err(DecodeError::Internal("a reference list past 15 entries"));
        }
        for (t, f) in to.iter_mut().zip(from) {
            let Some(i) = index(f) else {
                return Ok(None);
            };
            *t = i;
        }
    }
    Ok(Some(out))
}

/// A segment's parameters, its lists left empty, for the NAL unit at `offset` of `size` bytes
/// in the slice data.
fn slice_parameters(
    slice: &Slice,
    offset: u32,
    size: u32,
    last: bool,
) -> Result<SliceParameterBuffer, DecodeError> {
    let h = &slice.header;
    // `slice_data_byte_offset` counts the header's bytes with the emulation prevention bytes
    // taken out, as `va_dec_hevc.h` defines it and Intel's driver decodes only so; the bytes
    // taken out are counted beside it.
    let header_bytes = h.header_bits / 8;
    let data_offset = u32::try_from(header_bytes)
        .ok()
        .filter(|_| h.data_offset < u64::from(size) && h.data_offset >= header_bytes)
        .ok_or(DecodeError::Internal(
            "a slice segment header past its unit",
        ))?;
    let prevention = u16::try_from(h.data_offset - header_bytes).unwrap_or(u16::MAX);
    let bit = |on: bool, at: u32| u32::from(on) << at;
    let flags = bit(last, 0)
        | bit(h.dependent_slice_segment, 1)
        | u32::from(h.slice_type.idc() & 3) << 2
        | u32::from(h.colour_plane_id & 3) << 4
        | bit(h.slice_sao_luma, 6)
        | bit(h.slice_sao_chroma, 7)
        | bit(h.mvd_l1_zero, 8)
        | bit(h.cabac_init, 9)
        | bit(h.slice_temporal_mvp_enabled, 10)
        | bit(h.slice_deblocking_filter_disabled, 11)
        | bit(h.collocated_from_l0, 12)
        | bit(h.slice_loop_filter_across_slices_enabled, 13);
    let intra = h.slice_type == SliceType::I;
    let mut params = SliceParameterBuffer {
        slice_data_size: size,
        slice_data_offset: offset,
        slice_data_flag: SLICE_DATA_FLAG_ALL,
        slice_data_byte_offset: data_offset,
        slice_segment_address: h.slice_segment_address,
        ref_pic_list: [[NO_REFERENCE; MOST_REFERENCES]; 2],
        long_slice_flags: flags,
        collocated_ref_idx: if h.slice_temporal_mvp_enabled && !intra {
            h.collocated_ref_idx
        } else {
            NO_REFERENCE
        },
        num_ref_idx_l0_active_minus1: if intra {
            0
        } else {
            h.num_ref_idx_l0_active_minus1
        },
        num_ref_idx_l1_active_minus1: if h.slice_type == SliceType::B {
            h.num_ref_idx_l1_active_minus1
        } else {
            0
        },
        slice_qp_delta: h.slice_qp_delta,
        slice_cb_qp_offset: h.slice_cb_qp_offset,
        slice_cr_qp_offset: h.slice_cr_qp_offset,
        slice_beta_offset_div2: h.slice_beta_offset_div2,
        slice_tc_offset_div2: h.slice_tc_offset_div2,
        five_minus_max_num_merge_cand: h.five_minus_max_num_merge_cand,
        num_entry_point_offsets: u16::try_from(h.entry_point_offset_minus1.len())
            .map_err(|_| DecodeError::Internal("entry points past 2^16"))?,
        entry_offset_to_subset_array: 0,
        slice_data_num_emu_prevn_bytes: prevention,
        ..EMPTY
    };
    if let Some(table) = &h.pred_weight_table {
        params.luma_log2_weight_denom = table.luma_log2_weight_denom;
        params.delta_chroma_log2_weight_denom = table.delta_chroma_log2_weight_denom;
        let chroma_denom = i32::from(table.luma_log2_weight_denom)
            + i32::from(table.delta_chroma_log2_weight_denom);
        weights(&table.l0, chroma_denom, Lists::l0(&mut params));
        weights(&table.l1, chroma_denom, Lists::l1(&mut params));
    }
    Ok(params)
}

/// A slice parameter buffer with every field zero.
const EMPTY: SliceParameterBuffer = SliceParameterBuffer {
    slice_data_size: 0,
    slice_data_offset: 0,
    slice_data_flag: 0,
    slice_data_byte_offset: 0,
    slice_segment_address: 0,
    ref_pic_list: [[0; MOST_REFERENCES]; 2],
    long_slice_flags: 0,
    collocated_ref_idx: 0,
    num_ref_idx_l0_active_minus1: 0,
    num_ref_idx_l1_active_minus1: 0,
    slice_qp_delta: 0,
    slice_cb_qp_offset: 0,
    slice_cr_qp_offset: 0,
    slice_beta_offset_div2: 0,
    slice_tc_offset_div2: 0,
    luma_log2_weight_denom: 0,
    delta_chroma_log2_weight_denom: 0,
    delta_luma_weight_l0: [0; 15],
    luma_offset_l0: [0; 15],
    delta_chroma_weight_l0: [[0; 2]; 15],
    chroma_offset_l0: [[0; 2]; 15],
    delta_luma_weight_l1: [0; 15],
    luma_offset_l1: [0; 15],
    delta_chroma_weight_l1: [[0; 2]; 15],
    chroma_offset_l1: [[0; 2]; 15],
    five_minus_max_num_merge_cand: 0,
    num_entry_point_offsets: 0,
    entry_offset_to_subset_array: 0,
    slice_data_num_emu_prevn_bytes: 0,
    va_reserved: [0; 2],
};

/// One list's weight arrays in a slice parameter buffer.
struct Lists<'a> {
    delta_luma: &'a mut [i8; 15],
    luma_offset: &'a mut [i8; 15],
    delta_chroma: &'a mut [[i8; 2]; 15],
    chroma_offset: &'a mut [[i8; 2]; 15],
}

impl<'a> Lists<'a> {
    fn l0(p: &'a mut SliceParameterBuffer) -> Self {
        Self {
            delta_luma: &mut p.delta_luma_weight_l0,
            luma_offset: &mut p.luma_offset_l0,
            delta_chroma: &mut p.delta_chroma_weight_l0,
            chroma_offset: &mut p.chroma_offset_l0,
        }
    }

    fn l1(p: &'a mut SliceParameterBuffer) -> Self {
        Self {
            delta_luma: &mut p.delta_luma_weight_l1,
            luma_offset: &mut p.luma_offset_l1,
            delta_chroma: &mut p.delta_chroma_weight_l1,
            chroma_offset: &mut p.chroma_offset_l1,
        }
    }
}

/// Fills in one list's weights: the luma deltas and offsets as sent, the chroma deltas as sent
/// and the chroma offsets as `ChromaOffsetLX` (7-56) at 8 bits, which is what VA-API takes.
/// Entries the slice leaves out keep a delta and offset of 0, the default weight.
fn weights(list: &[PredWeight], chroma_denom: i32, to: Lists<'_>) {
    const HALF_RANGE: i32 = 128;
    let clip = |v: i32| i8::try_from(v.clamp(-128, 127)).unwrap_or(0);
    let entries = list
        .iter()
        .zip(to.delta_luma.iter_mut().zip(to.luma_offset.iter_mut()));
    let chroma = to.delta_chroma.iter_mut().zip(to.chroma_offset.iter_mut());
    for ((w, (dl, lo)), (dc, co)) in entries.zip(chroma) {
        if let Some((delta, offset)) = w.luma {
            *dl = clip(i32::from(delta));
            *lo = clip(offset);
        }
        let Some(pairs) = w.chroma else { continue };
        for ((delta, offset), (d, o)) in pairs.iter().zip(dc.iter_mut().zip(co.iter_mut())) {
            let weight = (1 << chroma_denom.clamp(0, 7)) + i32::from(*delta);
            let shifted = (HALF_RANGE * weight) >> chroma_denom.clamp(0, 7);
            *d = clip(i32::from(*delta));
            *o = clip((HALF_RANGE + offset - shifted).clamp(-HALF_RANGE, HALF_RANGE - 1));
        }
    }
}

/// The up-right diagonal scan of a block `N` samples wide (ITU-T H.265 6.5.3), as raster
/// positions.
fn diagonal<const N: usize, const M: usize>() -> [usize; M] {
    let mut scan = [0; M];
    let mut i = 0;
    let mut d = 0;
    // Each diagonal from its bottom-left sample up and to the right.
    while d < 2 * N {
        let mut x = 0;
        while x <= d {
            let y = d - x;
            if x < N && y < N {
                if let Some(entry) = scan.get_mut(i) {
                    *entry = y * N + x;
                }
                i += 1;
            }
            x += 1;
        }
        d += 1;
    }
    scan
}

fn raster<const M: usize>(coded: &[u8; M], scan: &[usize; M]) -> [u8; M] {
    let mut out = [0; M];
    for (&value, &at) in coded.iter().zip(scan) {
        if let Some(entry) = out.get_mut(at) {
            *entry = value;
        }
    }
    out
}

/// The scaling lists in raster order.
fn iq_matrix(lists: &ScalingLists) -> IqMatrixBuffer {
    let (scan_4x4, scan_8x8) = (diagonal::<4, 16>(), diagonal::<8, 64>());
    IqMatrixBuffer {
        scaling_list_4x4: lists.list_4x4.map(|l| raster(&l, &scan_4x4)),
        scaling_list_8x8: lists.list_8x8.map(|l| raster(&l, &scan_8x8)),
        scaling_list_16x16: lists.list_16x16.map(|l| raster(&l, &scan_8x8)),
        scaling_list_32x32: lists.list_32x32.map(|l| raster(&l, &scan_8x8)),
        scaling_list_dc_16x16: lists.dc_16x16,
        scaling_list_dc_32x32: lists.dc_32x32,
        va_reserved: [0; 4],
    }
}

#[cfg(test)]
mod tests;

impl crate::decoder::FrontEnd for pieria_gpu::decode::hevc::Stream {
    type Job = Job;

    fn new(limits: &pieria_core::Limits) -> Self {
        Self::new(limits)
    }

    fn push(
        &mut self,
        unit: &[u8],
        steps: &mut Vec<pieria_gpu::decode::hevc::HevcStep>,
    ) -> Result<(), DecodeError> {
        Self::push(self, unit, steps).map_err(DecodeError::from)
    }

    fn finish(
        &mut self,
        steps: &mut Vec<pieria_gpu::decode::hevc::HevcStep>,
    ) -> Result<(), DecodeError> {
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
        let colour = vui.and_then(|v| v.colour());
        Some((siting, colour.is_some_and(|c| c.full_range)))
    }

    /// Main streams decode with the Main profile, or Main 10 where the driver lacks Main;
    /// Main 10 streams with Main 10.
    fn profiles(format: &pieria_gpu::decode::Format) -> Result<&'static [i32], DecodeError> {
        use crate::ffi::profile::{HEVC_MAIN, HEVC_MAIN_10};
        Ok(match format.bit_depth {
            8 => &[HEVC_MAIN, HEVC_MAIN_10],
            _ => &[HEVC_MAIN_10],
        })
    }

    fn submit(
        &self,
        session: &mut crate::sys::Session,
        _: &[bool],
    ) -> Result<crate::decoder::Submitted, DecodeError> {
        let Some(b) =
            buffers(self, session.surfaces(), session.limits())?.filter(|b| !b.slices.is_empty())
        else {
            return Ok(crate::decoder::Submitted::Dropped);
        };
        let data = &self.bitstream;
        let slot = usize::from(self.slot);
        session.decode(slot, &b.picture, b.iq.as_ref(), &b.slices, data)?;
        Ok(crate::decoder::Submitted::Decoded)
    }
}
