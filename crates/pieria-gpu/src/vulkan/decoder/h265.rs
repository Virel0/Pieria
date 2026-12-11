//! H.265's part of a decoder: its parameter sets in the session parameters, and its own
//! structures for a decode (`StdVideoDecodeH265PictureInfo`, `StdVideoDecodeH265ReferenceInfo`
//! and their Vulkan wrappers), kept with the decode's [`Scope`] until the GPU is done with them.
//!
//! Vulkan's H.265 decoding reads each slice segment's header itself, entry points included, so
//! a picture of tiles or wavefronts needs nothing more than its segments' offsets.

mod parameter_sets;
mod pps;
mod sets;

use std::ptr;
use std::sync::Arc;

use ash::vk;
use ash::vk::native as std_video;
use pieria_core::Limits;
use pieria_headers::hevc::{Pps, Sps, Vps};

use self::sets::StdSets;
use super::coding::{self, Scope, ScopeParts};
use super::session::{Held, held};
use super::{FrontEnd, Picture, Session};
use crate::decode::hevc::{self, Job, PPS_IDS, SPS_IDS, VPS_IDS};
use crate::decode::{DecodeError, Format, Stats};

/// H.265 levels as `general_level_idc` gives them (the level times thirty), in the order
/// `StdVideoH265LevelIdc` numbers them from 0: 1, 2, 2.1, 3, 3.1, 4, 4.1, 5, 5.1, 5.2, 6, 6.1 and
/// 6.2.
const LEVELS: [u8; 13] = [30, 60, 63, 90, 93, 120, 123, 150, 153, 156, 180, 183, 186];

/// `StdVideoH265LevelIdc` for `general_level_idc`: that level, or the next the headers name
/// above it for a number between two; None past 6.2.
pub(super) fn std_level(level_idc: u8) -> Option<u32> {
    LEVELS
        .iter()
        .zip(0u32..)
        .find(|(idc, _)| **idc >= level_idc)
        .map(|(_, std)| std)
}

/// The H.265 parameter sets the session parameters hold, by ID.
pub(super) struct HeldSets {
    vps: Vec<Option<Arc<Vps>>>,
    sps: Vec<Option<Arc<Sps>>>,
    pps: Vec<Option<Arc<Pps>>>,
}

impl Default for HeldSets {
    fn default() -> Self {
        Self {
            vps: vec![None; VPS_IDS],
            sps: vec![None; SPS_IDS],
            pps: vec![None; PPS_IDS],
        }
    }
}

/// Puts `set` in `table` at `id`, saying whether the table held it, held another or nothing.
fn hold<T: PartialEq>(table: &mut [Option<Arc<T>>], id: u8, set: &Arc<T>) -> Held {
    let state = held(table.get(usize::from(id)), set);
    if let Some(entry) = table.get_mut(usize::from(id)) {
        *entry = Some(Arc::clone(set));
    }
    state
}

impl Session {
    /// Makes the session parameters hold the sets `job` is decoded under: adds those they
    /// lack, or, where one changed under the same ID (which an update can't do), waits for the
    /// GPU and makes new parameters with every set held so far.
    fn hold_hevc_sets(&mut self, job: &Job) -> Result<(), DecodeError> {
        let p = &job.picture;
        let ids = [p.vps_id, p.sps_id, p.pps_id];
        let in_range = ids.iter().zip([VPS_IDS, SPS_IDS, PPS_IDS]);
        if in_range
            .clone()
            .any(|(&id, count)| usize::from(id) >= count)
            || job.vps.vps_video_parameter_set_id != p.vps_id
            || job.sps.sps_video_parameter_set_id != p.vps_id
            || job.pps.pps_seq_parameter_set_id != p.sps_id
        {
            return Err(DecodeError::Internal("parameter set IDs that don't match"));
        }
        let held = &mut self.parameters.hevc;
        let states = [
            hold(&mut held.vps, p.vps_id, &job.vps),
            hold(&mut held.sps, p.sps_id, &job.sps),
            hold(&mut held.pps, p.pps_id, &job.pps),
        ];
        if states.iter().all(|s| *s == Held::Same) {
            return Ok(());
        }
        let profile = u32::from(job.format.profile_idc);
        if self.parameters.handle == vk::VideoSessionParametersKHR::null()
            || states.contains(&Held::Changed)
        {
            let held = &self.parameters.hevc;
            let vps: Vec<&Vps> = held.vps.iter().flatten().map(|v| &**v).collect();
            let sps: Vec<&Sps> = held.sps.iter().flatten().map(|s| &**s).collect();
            let pps = with_sequences(&held.pps, &held.sps);
            let sets = StdSets::new(&vps, &sps, &pps, profile);
            return self.create_hevc_parameters(&sets);
        }
        let pick = |state: &Held| *state == Held::Missing;
        let vps: Vec<&Vps> = pick(&states[0]).then_some(&*job.vps).into_iter().collect();
        let sps: Vec<&Sps> = pick(&states[1]).then_some(&*job.sps).into_iter().collect();
        let pps: Vec<(&Pps, &Sps)> = pick(&states[2])
            .then_some((&*job.pps, &*job.sps))
            .into_iter()
            .collect();
        let sets = StdSets::new(&vps, &sps, &pps, profile);
        let mut add = vk::VideoDecodeH265SessionParametersAddInfoKHR::default()
            .std_vp_ss(&sets.vps)
            .std_sp_ss(&sets.sps)
            .std_pp_ss(&sets.pps);
        // Each set added has an ID the parameters don't hold (its table had none there), and
        // the arrays the sets point to live in `sets` until the call returns.
        self.add_to_parameters(&mut add)
    }

    /// Makes new session parameters holding `sets`.
    fn create_hevc_parameters(&mut self, sets: &StdSets) -> Result<(), DecodeError> {
        let add = vk::VideoDecodeH265SessionParametersAddInfoKHR::default()
            .std_vp_ss(&sets.vps)
            .std_sp_ss(&sets.sps)
            .std_pp_ss(&sets.pps);
        let mut h265 = vk::VideoDecodeH265SessionParametersCreateInfoKHR::default()
            .max_std_vps_count(VPS_IDS as u32)
            .max_std_sps_count(SPS_IDS as u32)
            .max_std_pps_count(PPS_IDS as u32)
            .parameters_add_info(&add);
        // Every set comes from a table indexed by its ID, and the arrays the sets point to live
        // in `sets` until the call returns.
        self.replace_parameters(&mut h265)
    }
}

/// Each picture parameter set held, with the sequence parameter set it names, where that is
/// held too.
fn with_sequences<'a>(
    pps: &'a [Option<Arc<Pps>>],
    sps: &'a [Option<Arc<Sps>>],
) -> Vec<(&'a Pps, &'a Sps)> {
    pps.iter()
        .flatten()
        .filter_map(|p| {
            let s = sps.get(usize::from(p.pps_seq_parameter_set_id))?.as_ref()?;
            Some((&**p, &**s))
        })
        .collect()
}

/// Every structure one H.265 decode names: its codec's, and its [`Scope`].
pub(crate) struct Recorded {
    std_picture: std_video::StdVideoDecodeH265PictureInfo,
    slice_offsets: Vec<u32>,
    /// The picture to decode into's slot, then each reference's.
    std_slots: Vec<std_video::StdVideoDecodeH265ReferenceInfo>,
    dpb_infos: Vec<vk::VideoDecodeH265DpbSlotInfoKHR<'static>>,
    picture_info: vk::VideoDecodeH265PictureInfoKHR<'static>,
    scope: Option<Scope>,
}

impl Recorded {
    /// The decode's scope.
    pub(super) fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }
}

/// A slot's picture as `StdVideoDecodeH265ReferenceInfo` describes it.
fn std_reference(poc: i32, long_term: bool) -> std_video::StdVideoDecodeH265ReferenceInfo {
    let mut flags = std_video::StdVideoDecodeH265ReferenceInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: parameter_sets::clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_used_for_long_term_reference(u32::from(long_term));
    std_video::StdVideoDecodeH265ReferenceInfo {
        flags,
        PicOrderCntVal: poc,
    }
}

/// One of the picture's three current lists as the headers hold it: its slots, then 0xFF ("no
/// reference picture") for the entries it doesn't fill.
fn std_list(slots: &[u8]) -> [u8; 8] {
    let mut list = [0xFF; 8];
    for (entry, &slot) in list.iter_mut().zip(slots) {
        *entry = slot;
    }
    list
}

/// The picture being decoded as `StdVideoDecodeH265PictureInfo` describes it. Every picture
/// is stored and may be referred to, so each is marked a reference.
fn std_picture(job: &Job) -> std_video::StdVideoDecodeH265PictureInfo {
    let p = &job.picture;
    let mut flags = std_video::StdVideoDecodeH265PictureInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: parameter_sets::clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_IrapPicFlag(u32::from(p.irap));
    flags.set_IdrPicFlag(u32::from(p.idr));
    flags.set_IsReference(1);
    flags.set_short_term_ref_pic_set_sps_flag(u32::from(p.short_term_ref_pic_set_sps));
    std_video::StdVideoDecodeH265PictureInfo {
        flags,
        sps_video_parameter_set_id: p.vps_id,
        pps_seq_parameter_set_id: p.sps_id,
        pps_pic_parameter_set_id: p.pps_id,
        NumDeltaPocsOfRefRpsIdx: p.num_delta_pocs_of_ref_rps_idx,
        PicOrderCntVal: p.poc,
        NumBitsForSTRefPicSetInSlice: p.st_rps_bits,
        reserved: 0,
        RefPicSetStCurrBefore: std_list(&p.st_curr_before),
        RefPicSetStCurrAfter: std_list(&p.st_curr_after),
        RefPicSetLtCurr: std_list(&p.lt_curr),
    }
}

impl Picture for Job {
    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn bitstream(&self) -> &[u8] {
        &self.bitstream
    }

    fn check(&self, session: &Session) -> Result<(), DecodeError> {
        let slots: Vec<u8> = self.references.iter().map(|r| r.slot).collect();
        coding::check_slots(session, self.slot, &slots)?;
        let p = &self.picture;
        let lists = [&p.st_curr_before, &p.st_curr_after, &p.lt_curr];
        let total: usize = lists.iter().map(|l| l.len()).sum();
        if total > 8
            || lists
                .iter()
                .flat_map(|l| l.iter())
                .any(|s| !slots.contains(s))
        {
            return Err(DecodeError::Internal(
                "a reference set past the picture's slots",
            ));
        }
        coding::check_offsets(&self.slice_offsets, self.bitstream.len())
    }

    fn hold_parameter_sets(&self, session: &mut Session) -> Result<(), DecodeError> {
        session.hold_hevc_sets(self)
    }

    fn recorded(&self, session: &Session, source: vk::Buffer, range: u64) -> coding::Recorded {
        let setup = std_reference(self.picture.poc, false);
        let references = self
            .references
            .iter()
            .map(|r| std_reference(r.poc, r.long_term));
        let mut r = Box::new(Recorded {
            std_picture: std_picture(self),
            slice_offsets: self.slice_offsets.clone(),
            std_slots: std::iter::once(setup).chain(references).collect(),
            dpb_infos: Vec::new(),
            picture_info: vk::VideoDecodeH265PictureInfoKHR::default(),
            scope: None,
        });
        r.dpb_infos = r
            .std_slots
            .iter()
            .map(|s| vk::VideoDecodeH265DpbSlotInfoKHR {
                p_std_reference_info: s,
                ..Default::default()
            })
            .collect();
        r.picture_info = vk::VideoDecodeH265PictureInfoKHR {
            p_std_picture_info: &r.std_picture,
            slice_segment_count: u32::try_from(r.slice_offsets.len()).unwrap_or(0),
            p_slice_segment_offsets: r.slice_offsets.as_ptr(),
            ..Default::default()
        };
        let slots: Vec<u8> = std::iter::once(self.slot)
            .chain(self.references.iter().map(|r| r.slot))
            .collect();
        let dpb_infos: Vec<*const std::ffi::c_void> = r
            .dpb_infos
            .iter()
            .map(|d| ptr::from_ref(d).cast())
            .collect();
        let extents = vec![self.format.coded_extent; slots.len()];
        let parts = ScopeParts {
            slots: &slots,
            extents: &extents,
            dpb_infos: &dpb_infos,
            picture: ptr::from_ref(&r.picture_info).cast(),
            source,
            range,
        };
        r.scope = Some(Scope::new(session, &parts));
        coding::Recorded::H265(r)
    }
}

impl FrontEnd for hevc::Stream {
    type Job = hevc::Job;
    fn new(limits: &Limits) -> Self {
        hevc::Stream::new(limits)
    }
    fn push(&mut self, nal: &[u8], steps: &mut Vec<hevc::HevcStep>) -> Result<(), DecodeError> {
        hevc::Stream::push(self, nal, steps)
    }
    fn finish(&mut self, steps: &mut Vec<hevc::HevcStep>) {
        hevc::Stream::finish(self, steps);
    }
    fn stats(&self) -> Stats {
        hevc::Stream::stats(self)
    }
    fn set_tag(&mut self, tag: Option<u64>) {
        hevc::Stream::set_tag(self, tag);
    }
    #[cfg(feature = "dolby-vision-5")]
    fn take_unshown(&mut self, keep: bool) -> Vec<Option<u64>> {
        hevc::Stream::report_unshown(self, keep);
        hevc::Stream::take_unshown(self)
    }
}

#[cfg(test)]
mod tests;
