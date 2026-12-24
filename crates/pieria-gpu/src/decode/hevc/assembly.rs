//! One H.265 picture's slice segments gathered into a [`Job`], and the checks that keep out what
//! the GPU path doesn't decode.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::hevc::{Picture, Pps, RefLists, RefPicSet, SliceHeader, Sps, Vps, slot_count};

use super::{Job, MOST_CURRENT, PictureInfo, Slice, SlotReference};
use crate::decode::error::unsupported;
use crate::decode::{Codec, DecodeError, Format};

/// A start code, put before each slice segment as Vulkan takes them.
const START_CODE: [u8; 3] = [0, 0, 1];

/// The most tile columns and rows a picture parameter set may have, as Vulkan's
/// `StdVideoH265PictureParameterSet` holds them (`column_width_minus1` and `row_height_minus1`
/// have 19 and 21 entries); H.265's levels allow no more (table A.6).
const MOST_TILE_COLUMNS: u8 = 20;
const MOST_TILE_ROWS: u8 = 22;

/// The format of a sequence the GPU path decodes, or why it doesn't: 4:2:0 at 8 or 10 bits,
/// luma and chroma alike, in a stream that conforms to the Main or Main 10 profile (Main Still
/// Picture streams do too) and uses none of the range extensions' tools. 8-bit streams are
/// decoded with the Main profile's tools and 10-bit ones with Main 10's, as Vulkan's decode
/// profiles and the NV12 and P010 pictures Pieria reads out take them.
pub(super) fn format(sps: &Sps) -> Result<Format, DecodeError> {
    let general = sps.profile_tier_level.general;
    if !(general.conforms_to(1) || general.conforms_to(2) || general.conforms_to(3)) {
        return Err(unsupported(format!(
            "H.265 profile {} (only Main and Main 10 are decoded on a GPU)",
            general.profile_idc
        )));
    }
    if sps.chroma_format_idc != 1 || sps.separate_colour_plane {
        return Err(unsupported(
            "H.265 other than 4:2:0 (only 4:2:0 is decoded on a GPU)",
        ));
    }
    let depth = sps.bit_depth_luma_minus8;
    if depth != sps.bit_depth_chroma_minus8 || !matches!(depth, 0 | 2) {
        return Err(unsupported(
            "H.265 other than 8 or 10 bits, luma and chroma alike",
        ));
    }
    if sps.range_extension.is_some_and(|e| e != Default::default()) {
        return Err(unsupported("H.265 range extension tools"));
    }
    Ok(described(sps))
}

/// The format of a sequence of 4:2:0 pictures of 8 or 10 bits, whatever its profile.
pub(in crate::decode) fn described(sps: &Sps) -> Format {
    let depth = sps.bit_depth_luma_minus8;
    let (crop_w, crop_h) = sps.cropped_size();
    let [left, _, top, _] = sps.conformance_window.unwrap_or([0; 4]);
    // The window counts chroma samples, two luma samples each way in 4:2:0 (table 6-1);
    // parsing checked it leaves a picture.
    let slots = u8::try_from(slot_count(sps)).unwrap_or(u8::MAX);
    let buffering = sps.highest_ordering().max_dec_pic_buffering_minus1;
    Format {
        codec: Codec::H265,
        profile_idc: if depth == 0 { 1 } else { 2 },
        level_idc: sps.profile_tier_level.general_level_idc,
        bit_depth: depth.saturating_add(8),
        coded_extent: [
            sps.pic_width_in_luma_samples,
            sps.pic_height_in_luma_samples,
        ],
        crop: [
            left.saturating_mul(2),
            top.saturating_mul(2),
            crop_w,
            crop_h,
        ],
        interlaced: false,
        slots,
        references: buffering.max(1),
    }
}

/// Refuses a picture parameter set using range extension tools, or with more tiles than
/// Vulkan's structure holds.
pub(super) fn check_pps(pps: &Pps) -> Result<(), DecodeError> {
    if pps
        .range_extension
        .as_ref()
        .is_some_and(|e| *e != Default::default())
    {
        return Err(unsupported("H.265 range extension tools"));
    }
    if pps.tiles.as_ref().is_some_and(|t| {
        t.num_tile_columns_minus1 >= MOST_TILE_COLUMNS || t.num_tile_rows_minus1 >= MOST_TILE_ROWS
    }) {
        return Err(unsupported(
            "H.265 pictures of more than 20 tile columns or 22 rows",
        ));
    }
    Ok(())
}

/// What the first segment of a picture says of it, as Vulkan's picture information takes it,
/// the lists left empty.
fn picture_info(sps: &Sps, slice: &SliceHeader, poc: i32) -> PictureInfo {
    let own = (!slice.nal.is_idr() && !slice.short_term_ref_pic_set_sps_flag)
        .then_some(slice.short_term_ref_pic_set.as_ref())
        .flatten();
    // A slice header's own set is number num_short_term_ref_pic_sets, predicted from the set
    // delta_idx_minus1 + 1 before it (7-59).
    let reference = own
        .and_then(|set| set.inter_ref_pic_set_prediction)
        .and_then(|p| {
            let count = sps.short_term_ref_pic_sets.len();
            let index = count.checked_sub(usize::from(p.delta_idx_minus1) + 1)?;
            sps.short_term_ref_pic_sets.get(index)
        });
    PictureInfo {
        vps_id: sps.sps_video_parameter_set_id,
        sps_id: sps.sps_seq_parameter_set_id,
        pps_id: slice.slice_pic_parameter_set_id,
        irap: slice.nal.is_irap(),
        idr: slice.nal.is_idr(),
        poc,
        short_term_ref_pic_set_sps: slice.short_term_ref_pic_set_sps_flag,
        st_rps_bits: u16::try_from(slice.st_rps_bits).unwrap_or(u16::MAX),
        num_delta_pocs_of_ref_rps_idx: reference.map_or(0, |set| {
            u8::try_from(set.num_delta_pocs()).unwrap_or(u8::MAX)
        }),
        st_curr_before: Vec::new(),
        st_curr_after: Vec::new(),
        lt_curr: Vec::new(),
    }
}

/// A picture whose slice segments are being gathered.
#[derive(Debug)]
pub(super) struct Assembly {
    format: Format,
    vps: Arc<Vps>,
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    /// The picture's first slice segment.
    pub(super) first: SliceHeader,
    /// The independent slice segment the next dependent ones continue: None once a segment
    /// was left out, until the next independent one is added.
    pub(super) independent: Option<SliceHeader>,
    picture: Picture,
    bitstream: Vec<u8>,
    slice_offsets: Vec<u32>,
    slices: Vec<Slice>,
    /// The most segments it may have: one per coding tree block.
    most_slices: usize,
}

impl Assembly {
    /// Begins gathering the picture `picture` the decoded picture buffer began for `first`.
    pub(super) fn new(
        format: Format,
        sets: (Arc<Vps>, Arc<Sps>, Arc<Pps>),
        first: SliceHeader,
        picture: Picture,
        limits: &Limits,
    ) -> Self {
        let (vps, sps, pps) = sets;
        let blocks = u64::from(sps.pic_size_in_ctbs());
        let most_slices = usize::try_from(blocks.min(limits.max_elements)).unwrap_or(0);
        Self {
            format,
            vps,
            sps,
            pps,
            independent: Some(first.clone()),
            first,
            picture,
            bitstream: Vec::new(),
            slice_offsets: Vec::new(),
            slices: Vec::new(),
            most_slices,
        }
    }

    /// The slot the picture decodes into.
    pub(super) fn slot(&self) -> u8 {
        self.picture.slot
    }

    /// The parameter sets the picture is decoded under.
    pub(super) fn sets(&self) -> (&Arc<Sps>, &Arc<Pps>) {
        (&self.sps, &self.pps)
    }

    /// Adds the slice segment `nal`, whose header is `slice` and reference lists `lists`, or says
    /// it can't: it would pass the most segments a picture has, or `limits`' largest allocation.
    pub(super) fn add(
        &mut self,
        nal: &[u8],
        slice: &SliceHeader,
        lists: RefLists,
        limits: &Limits,
    ) -> bool {
        let at = self.bitstream.len();
        let end = (at as u64)
            .saturating_add(START_CODE.len() as u64)
            .saturating_add(nal.len() as u64);
        let Ok(offset) = u32::try_from(at) else {
            return false;
        };
        if self.slice_offsets.len() >= self.most_slices
            || end > u64::from(u32::MAX)
            || limits.allocation(end, 0).is_err()
        {
            return false;
        }
        self.bitstream.extend_from_slice(&START_CODE);
        self.bitstream.extend_from_slice(nal);
        self.slice_offsets.push(offset);
        self.slices.push(Slice {
            header: slice.clone(),
            lists,
        });
        true
    }

    /// Whether the picture in `slot`, one its set names, holds samples: it was handed on to
    /// decode (`decoded` says so for each slot) and isn't one clause 8.3.3 made up.
    pub(super) fn filled(&self, slot: u8, decoded: &[bool]) -> bool {
        decoded.get(usize::from(slot)) == Some(&true)
            && self
                .picture
                .references
                .iter()
                .any(|r| r.slot == slot && !r.generated)
    }

    /// The job to decode the picture, once its segments are in, where `decoded` says which
    /// slots hold a picture handed on to decode. None when it has no segments, the buffer gave
    /// it what the format can't hold, or its set names more pictures than Vulkan takes, or
    /// only pictures with no samples.
    pub(super) fn job(self, decoded: &[bool]) -> Option<Job> {
        let format = self.format;
        let slot = self.picture.slot;
        if self.slice_offsets.is_empty() || slot >= format.slots {
            return None;
        }
        let mut references: Vec<SlotReference> = Vec::new();
        for r in &self.picture.references {
            let filled = decoded.get(usize::from(r.slot)) == Some(&true) && !r.generated;
            let taken = references.iter().any(|o| o.slot == r.slot);
            if r.slot == slot || r.slot >= format.slots || taken {
                return None;
            }
            if filled {
                references.push(SlotReference {
                    slot: r.slot,
                    poc: r.poc,
                    long_term: r.long_term,
                });
            }
        }
        if references.len() > usize::from(format.references) {
            return None;
        }
        let mut picture = picture_info(&self.sps, &self.first, self.picture.poc);
        let lists = current_lists(&self.picture.rps, &references, self.picture.poc)?;
        [
            picture.st_curr_before,
            picture.st_curr_after,
            picture.lt_curr,
        ] = lists;
        let job = Job {
            format,
            vps: self.vps,
            sps: self.sps,
            pps: self.pps,
            picture,
            slot,
            references,
            bitstream: self.bitstream,
            slice_offsets: self.slice_offsets,
            slices: self.slices,
        };
        Some(job)
    }
}

/// The set's three current lists as slots each holding a decoded picture: an entry naming a
/// picture that isn't there, or one with no samples, names the decoded reference nearest the
/// current picture, whose order count is `poc`, in output order instead (the earlier of two as
/// near). None where the lists hold more than Vulkan takes, or an entry has no decoded
/// reference to stand in for it.
fn current_lists(rps: &RefPicSet, references: &[SlotReference], poc: i32) -> Option<[Vec<u8>; 3]> {
    let stand_in = references
        .iter()
        .min_by_key(|r| ((i64::from(r.poc) - i64::from(poc)).abs(), r.poc))
        .map(|r| r.slot);
    let resolve = |list: &[Option<u8>]| -> Option<Vec<u8>> {
        list.iter()
            .map(|entry| match entry {
                Some(slot) if references.iter().any(|r| r.slot == *slot) => Some(*slot),
                _ => stand_in,
            })
            .collect()
    };
    let lists = [
        resolve(&rps.st_curr_before)?,
        resolve(&rps.st_curr_after)?,
        resolve(&rps.lt_curr)?,
    ];
    if lists.iter().map(Vec::len).sum::<usize>() > MOST_CURRENT {
        return None;
    }
    Some(lists)
}
