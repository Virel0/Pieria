//! H.265's parameter sets in the headers' structures, with every array their pointers name.

use ash::vk::native as std_video;
use pieria_headers::hevc::{Pps, Sps, Vps};

use super::parameter_sets::{
    std_buffering, std_long_term, std_ptl, std_scaling, std_short_term, std_sps, std_vps,
};
use super::pps::std_pps;

/// Where one sequence parameter set's arrays are, by index into [`StdSets`]' vectors.
struct SpsArrays {
    ptl: usize,
    buffering: usize,
    lists: Option<usize>,
    short_term: usize,
    long_term: Option<usize>,
}

/// Parameter sets in the headers' structures, with every array their pointers name. Once made
/// it isn't changed, so the pointers stay valid for as long as it lives.
pub(in crate::vulkan::decoder) struct StdSets {
    pub(in crate::vulkan::decoder) vps: Vec<std_video::StdVideoH265VideoParameterSet>,
    pub(in crate::vulkan::decoder) sps: Vec<std_video::StdVideoH265SequenceParameterSet>,
    pub(in crate::vulkan::decoder) pps: Vec<std_video::StdVideoH265PictureParameterSet>,
    // Pointed to by the sets above; filled before any pointer to them is taken, and never
    // changed after.
    ptls: Vec<std_video::StdVideoH265ProfileTierLevel>,
    buffering: Vec<std_video::StdVideoH265DecPicBufMgr>,
    lists: Vec<std_video::StdVideoH265ScalingLists>,
    short_terms: Vec<Vec<std_video::StdVideoH265ShortTermRefPicSet>>,
    long_terms: Vec<std_video::StdVideoH265LongTermRefPicsSps>,
}

impl StdSets {
    /// The headers' structures for the sets given, each picture parameter set with the sequence
    /// parameter set it names, all described as of the profile `profile_idc` (the one the
    /// session decodes). A sequence parameter set whose sets don't fit the headers' arrays is
    /// left out; the stream's front end refuses such a sequence before it gets here.
    pub(in crate::vulkan::decoder) fn new(
        vps: &[&Vps],
        sps: &[&Sps],
        pps: &[(&Pps, &Sps)],
        profile_idc: u32,
    ) -> Self {
        let mut sets = Self {
            vps: Vec::with_capacity(vps.len()),
            sps: Vec::with_capacity(sps.len()),
            pps: Vec::with_capacity(pps.len()),
            ptls: Vec::new(),
            buffering: Vec::new(),
            lists: Vec::new(),
            short_terms: Vec::new(),
            long_terms: Vec::new(),
        };
        let mut vps_arrays = Vec::with_capacity(vps.len());
        for v in vps {
            sets.vps.push(std_vps(v));
            sets.ptls.push(std_ptl(&v.profile_tier_level, profile_idc));
            sets.buffering.push(std_buffering(&v.sub_layer_ordering));
            vps_arrays.push((sets.ptls.len() - 1, sets.buffering.len() - 1));
        }
        let mut sps_arrays = Vec::with_capacity(sps.len());
        for s in sps {
            if let Some(arrays) = sets.sps_arrays(s, profile_idc) {
                sets.sps.push(std_sps(s));
                sps_arrays.push(arrays);
            }
        }
        let mut pps_arrays = Vec::with_capacity(pps.len());
        for (p, s) in pps {
            sets.pps.push(std_pps(p, s));
            pps_arrays.push(p.scaling_list_data.as_ref().map(|lists| {
                sets.lists.push(std_scaling(lists));
                sets.lists.len() - 1
            }));
        }
        sets.point(&vps_arrays, &sps_arrays, &pps_arrays);
        sets
    }

    /// Fills the arrays one sequence parameter set points to, giving where they are; None
    /// (leaving nothing filled) where its sets don't fit the headers' arrays.
    fn sps_arrays(&mut self, s: &Sps, profile_idc: u32) -> Option<SpsArrays> {
        let short_term: Option<Vec<_>> = s
            .short_term_ref_pic_sets
            .iter()
            .map(std_short_term)
            .collect();
        let long_term = match &s.long_term_ref_pics {
            Some(pics) => Some(std_long_term(pics)?),
            None => None,
        };
        self.short_terms.push(short_term?);
        self.ptls.push(std_ptl(&s.profile_tier_level, profile_idc));
        self.buffering.push(std_buffering(&s.sub_layer_ordering));
        let lists = s.scaling_lists().map(|lists| {
            self.lists.push(std_scaling(&lists));
            self.lists.len() - 1
        });
        let long_term = long_term.map(|lt| {
            self.long_terms.push(lt);
            self.long_terms.len() - 1
        });
        Some(SpsArrays {
            ptl: self.ptls.len() - 1,
            buffering: self.buffering.len() - 1,
            lists,
            short_term: self.short_terms.len() - 1,
            long_term,
        })
    }

    /// Points each set at its arrays, all of them now in place.
    fn point(
        &mut self,
        vps_arrays: &[(usize, usize)],
        sps_arrays: &[SpsArrays],
        pps_arrays: &[Option<usize>],
    ) {
        for (std, &(ptl, buffering)) in self.vps.iter_mut().zip(vps_arrays) {
            if let Some(ptl) = self.ptls.get(ptl) {
                std.pProfileTierLevel = ptl;
            }
            if let Some(buffering) = self.buffering.get(buffering) {
                std.pDecPicBufMgr = buffering;
            }
        }
        for (std, a) in self.sps.iter_mut().zip(sps_arrays) {
            if let Some(ptl) = self.ptls.get(a.ptl) {
                std.pProfileTierLevel = ptl;
            }
            if let Some(buffering) = self.buffering.get(a.buffering) {
                std.pDecPicBufMgr = buffering;
            }
            if let Some(lists) = a.lists.and_then(|i| self.lists.get(i)) {
                std.pScalingLists = lists;
            }
            if let Some(sets) = self.short_terms.get(a.short_term).filter(|s| !s.is_empty()) {
                std.pShortTermRefPicSet = sets.as_ptr();
            }
            if let Some(lt) = a.long_term.and_then(|i| self.long_terms.get(i)) {
                std.pLongTermRefPicsSps = lt;
            }
        }
        for (std, lists) in self.pps.iter_mut().zip(pps_arrays) {
            if let Some(lists) = lists.and_then(|i| self.lists.get(i)) {
                std.pScalingLists = lists;
            }
        }
    }
}
