//! H.265's picture parameters for NVDEC (`CUVIDHEVCPICPARAMS`), from the front end's [`Job`].

use pieria_core::Limits;
use pieria_gpu::decode::hevc::{HevcStep, Job, Stream};
use pieria_gpu::decode::{Format, Stats};
use pieria_headers::hevc::{ScalingLists, SliceType};

use super::units::{Front, Picture, Places, Unit};
use crate::Error;
use crate::ffi::cuvid::{self, HEVC_CURRENT, HEVC_REFERENCES, HevcPicParams};
use crate::sys::Params;

/// The factors where a sequence has no scaling lists: 16 for all (ITU-T H.265 clause 8.6.4.2).
const FLAT: ScalingLists = ScalingLists {
    list_4x4: [[16; 16]; 6],
    list_8x8: [[16; 64]; 6],
    list_16x16: [[16; 64]; 6],
    list_32x32: [[16; 64]; 2],
    dc_16x16: [16; 6],
    dc_32x32: [16; 2],
};

impl Front for Stream {
    type Job = Job;

    fn new(limits: &Limits) -> Self {
        Self::new(limits)
    }

    fn push(&mut self, unit: &[u8], steps: &mut Vec<HevcStep>) -> Result<(), Error> {
        Ok(Self::push(self, unit, steps)?)
    }

    fn finish(&mut self, steps: &mut Vec<HevcStep>) -> Result<(), Error> {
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
    const CODEC: (u32, &'static str) = (cuvid::CODEC_HEVC, "H.265");

    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn data(&self) -> (&[u8], &[u32]) {
        (&self.bitstream, &self.slice_offsets)
    }

    /// The front end infers no frames, naming a stored picture for each missing one itself, so every slot
    /// it names holds one.
    fn picture(&self, _: &Places) -> Result<Picture, Error> {
        Ok(Picture {
            codec: Params::Hevc(Box::new(parameters(self)?)),
            field: None,
            // Any picture may be one: only what refers to it says so.
            reference: true,
            intra: self
                .slices
                .iter()
                .all(|s| s.header.slice_type == SliceType::I),
        })
    }

    fn repeating(&self, _: u8, _: &Places) -> Result<(Picture, Vec<u8>), Error> {
        Err(Error::Driver("an H.265 frame inferred"))
    }
}

/// A current list as places among `job`'s references, and how many it has.
fn current(job: &Job, slots: &[u8]) -> Result<([u8; HEVC_CURRENT], i32), Error> {
    let mut list = [0; HEVC_CURRENT];
    if slots.len() > HEVC_CURRENT {
        return Err(Error::Driver("an H.265 list of more than 8 pictures"));
    }
    for (to, slot) in list.iter_mut().zip(slots) {
        *to = job
            .references
            .iter()
            .position(|r| r.slot == *slot)
            .and_then(|at| u8::try_from(at).ok())
            .ok_or(Error::Driver("an H.265 list naming a picture not stored"))?;
    }
    Ok((list, i32::try_from(slots.len()).unwrap_or(0)))
}

/// Checks `job` against NVDEC's surfaces and gives its parameters, without a GPU.
pub(crate) fn parameters(job: &Job) -> Result<HevcPicParams, Error> {
    let outside = |slot: u8| slot >= job.format.slots;
    if outside(job.slot)
        || job.references.len() > HEVC_REFERENCES
        || job
            .references
            .iter()
            .any(|r| outside(r.slot) || r.slot == job.slot)
    {
        return Err(Error::Driver("an H.265 picture naming a surface it can't"));
    }
    let p = &job.picture;
    let (st_before, before) = current(job, &p.st_curr_before)?;
    let (st_after, after) = current(job, &p.st_curr_after)?;
    let (lt, long) = current(job, &p.lt_curr)?;
    let mut ref_pic_idx = [-1; HEVC_REFERENCES];
    let mut pic_order_cnt_val = [0; HEVC_REFERENCES];
    let mut is_long_term = [0; HEVC_REFERENCES];
    let entries = ref_pic_idx.iter_mut().zip(&mut pic_order_cnt_val);
    for (((slot, poc), term), r) in entries.zip(&mut is_long_term).zip(&job.references) {
        (*slot, *poc, *term) = (i32::from(r.slot), r.poc, u8::from(r.long_term));
    }
    let lists = if job.sps.scaling_list_enabled {
        job.pps
            .scaling_list_data
            .or(job.sps.scaling_list_data)
            .unwrap_or(ScalingLists::DEFAULT)
    } else {
        FLAT
    };
    Ok(HevcPicParams {
        irap_pic_flag: u8::from(p.irap),
        idr_pic_flag: u8::from(p.idr),
        num_bits_for_short_term_rps_in_slice: i32::from(p.st_rps_bits),
        num_delta_pocs_of_ref_rps_idx: i32::from(p.num_delta_pocs_of_ref_rps_idx),
        num_poc_total_curr: before + after + long,
        num_poc_st_curr_before: before,
        num_poc_st_curr_after: after,
        num_poc_lt_curr: long,
        curr_pic_order_cnt_val: p.poc,
        ref_pic_idx,
        pic_order_cnt_val,
        is_long_term,
        ref_pic_set_st_curr_before: st_before,
        ref_pic_set_st_curr_after: st_after,
        ref_pic_set_lt_curr: lt,
        scaling_list_4x4: lists.list_4x4,
        scaling_list_8x8: lists.list_8x8,
        scaling_list_16x16: lists.list_16x16,
        scaling_list_32x32: lists.list_32x32,
        scaling_list_dc_16x16: lists.dc_16x16,
        scaling_list_dc_32x32: lists.dc_32x32,
        ..sets::parameters(&job.sps, &job.pps)
    })
}

mod sets;
#[cfg(test)]
mod tests;
