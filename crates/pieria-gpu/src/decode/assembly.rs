//! One picture's slices gathered into a [`Job`], and the checks that keep out what the GPU path
//! doesn't decode.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::h264::{
    Marking, Mmco, PicOrderCnt, Picture, Pps, RefLists, RefPicMarking, Reference, SliceHeader,
    SliceKind, Sps, slot_count,
};

use super::error::unsupported;
use super::{Codec, DecodeError, Format, Job, PictureInfo, ReferenceInfo, Slice, SlotReference};

/// A start code, put before each slice as Vulkan takes them.
const START_CODE: [u8; 3] = [0, 0, 1];

/// The format of a sequence the GPU path decodes, or why it doesn't: Baseline, Main and High
/// profiles at 4:2:0 and 8 bits, as Vulkan's H.264 decode profiles and the NV12 pictures
/// Pieria reads out take them. Extended profile is refused for its data partitioning and SP
/// and SI slices, and the High 10, 4:2:2 and 4:4:4 profiles for their formats.
pub(super) fn format(sps: &Sps) -> Result<Format, DecodeError> {
    if !matches!(sps.profile_idc, 66 | 77 | 100) {
        return Err(unsupported(format!(
            "H.264 profile {} (only Baseline, Main and High are decoded on a GPU)",
            sps.profile_idc
        )));
    }
    if sps.chroma_format_idc != 1
        || sps.bit_depth_luma_minus8 != 0
        || sps.bit_depth_chroma_minus8 != 0
    {
        return Err(unsupported(
            "H.264 other than 4:2:0 at 8 bits (only that is decoded on a GPU)",
        ));
    }
    Ok(described(sps))
}

/// The format of a sequence of 4:2:0 pictures, whether or not [`format`] takes it.
pub(super) fn described(sps: &Sps) -> Format {
    let width = sps.width_in_mbs().saturating_mul(16);
    let height = sps.frame_height_in_mbs().saturating_mul(16);
    let (crop_w, crop_h) = sps.cropped_size();
    let [left, _, top, _] = sps.crop.unwrap_or([0; 4]);
    // Crop units of 4:2:0: two samples across, two rows down in frames and four in a stream
    // that may code fields (table 6-1, 7-19 to 7-22). Parsing checked the crop fits.
    let unit_y = if sps.frame_mbs_only { 2 } else { 4 };
    let slots = u8::try_from(slot_count(sps)).unwrap_or(u8::MAX);
    Format {
        codec: Codec::H264,
        profile_idc: sps.profile_idc,
        level_idc: sps.level_idc,
        bit_depth: sps.bit_depth_luma_minus8.saturating_add(8),
        coded_extent: [width, height],
        crop: [
            left.saturating_mul(2),
            top.saturating_mul(unit_y),
            crop_w,
            crop_h,
        ],
        interlaced: !sps.frame_mbs_only,
        slots,
        references: sps.max_num_ref_frames.max(1),
    }
}

/// Refuses a picture parameter set with slice groups (flexible macroblock ordering), which
/// Vulkan's H.264 picture parameter sets can't describe.
pub(super) fn check_pps(pps: &Pps) -> Result<(), DecodeError> {
    match pps.slice_groups {
        Some(_) => Err(unsupported(
            "H.264 slice groups (flexible macroblock ordering)",
        )),
        None => Ok(()),
    }
}

/// Refuses SP and SI slices (Extended profile), and field pictures, which no stream at hand
/// can check against a reference decoder yet.
pub(super) fn check_slice(slice: &SliceHeader) -> Result<(), DecodeError> {
    if matches!(slice.kind(), SliceKind::Sp | SliceKind::Si) {
        return Err(unsupported("H.264 SP and SI slices (Extended profile)"));
    }
    if slice.field_pic {
        return Err(unsupported(
            "H.264 field pictures (frames, MBAFF included, are decoded)",
        ));
    }
    Ok(())
}

/// Whether `slice` is the first of a new picture after `last`, the last slice read (H.264
/// clause 7.4.1.2.4), in a sequence with order counts of type `order_type`.
pub(super) fn starts_picture(last: &SliceHeader, slice: &SliceHeader, order_type: u8) -> bool {
    let reference_changes =
        last.nal_ref_idc != slice.nal_ref_idc && (last.nal_ref_idc == 0 || slice.nal_ref_idc == 0);
    let counts_change = match order_type {
        0 => {
            last.pic_order_cnt_lsb != slice.pic_order_cnt_lsb
                || last.delta_pic_order_cnt_bottom != slice.delta_pic_order_cnt_bottom
        }
        1 => last.delta_pic_order_cnt != slice.delta_pic_order_cnt,
        _ => false,
    };
    last.frame_num != slice.frame_num
        || last.pic_parameter_set_id != slice.pic_parameter_set_id
        || last.field_pic != slice.field_pic
        || (slice.field_pic && last.bottom_field != slice.bottom_field)
        || reference_changes
        || counts_change
        || last.idr != slice.idr
        || (last.idr && slice.idr && last.idr_pic_id != slice.idr_pic_id)
}

/// A stored reference as its slot describes it.
fn reference_info(r: &Reference) -> ReferenceInfo {
    let long_term = [r.top, r.bottom].into_iter().find_map(|m| match m {
        Some(Marking::LongTerm(index)) => Some(index),
        _ => None,
    });
    let frame_num = long_term.unwrap_or(r.frame_num);
    ReferenceInfo {
        frame_num: u16::try_from(frame_num).unwrap_or(u16::MAX),
        order: counts(&r.order),
        long_term: long_term.is_some(),
        non_existing: r.non_existing,
    }
}

fn counts(order: &PicOrderCnt) -> [i32; 2] {
    [order.top.unwrap_or(0), order.bottom.unwrap_or(0)]
}

/// The long-term frame index the picture's own marking gives it, if any.
fn own_long_term(slice: &SliceHeader) -> Option<u32> {
    match &slice.dec_ref_pic_marking {
        Some(RefPicMarking::Idr {
            long_term_reference: true,
            ..
        }) => Some(0),
        Some(RefPicMarking::Adaptive(ops)) => ops.iter().find_map(|op| match op {
            Mmco::CurrentToLongTerm(index) => Some(*index),
            _ => None,
        }),
        _ => None,
    }
}

/// A picture whose slices are being gathered.
#[derive(Debug)]
pub(super) struct Assembly {
    format: Format,
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    first: SliceHeader,
    picture: Picture,
    intra: bool,
    bitstream: Vec<u8>,
    slice_offsets: Vec<u32>,
    slices: Vec<Slice>,
    /// The bytes the slices hold ([`Slice::footprint`]).
    held: u64,
    /// The most slices it may have: one per macroblock.
    most_slices: usize,
}

impl Assembly {
    /// Begins gathering the picture `picture` the decoded picture buffer began for `first`.
    pub(super) fn new(
        format: Format,
        sps: Arc<Sps>,
        pps: Arc<Pps>,
        first: SliceHeader,
        picture: Picture,
        limits: &Limits,
    ) -> Self {
        let macroblocks =
            u64::from(format.coded_extent[0] / 16) * u64::from(format.coded_extent[1] / 16);
        let most_slices = usize::try_from(macroblocks.min(limits.max_elements)).unwrap_or(0);
        Self {
            format,
            sps,
            pps,
            first,
            picture,
            intra: true,
            bitstream: Vec::new(),
            slice_offsets: Vec::new(),
            slices: Vec::new(),
            held: 0,
            most_slices,
        }
    }

    /// The slot the picture decodes into.
    pub(super) fn slot(&self) -> u8 {
        self.picture.slot
    }

    /// Adds the slice `nal`, whose header is `slice` and reference lists `lists`, or says it
    /// can't: it would pass the most slices a picture has, or its bitstream or the slices it
    /// keeps would pass `limits`' largest allocation.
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
        let kept = Slice {
            header: slice.clone(),
            lists,
        };
        let held = self.held.saturating_add(kept.footprint());
        if self.slice_offsets.len() >= self.most_slices
            || end > u64::from(u32::MAX)
            || limits.allocation(end, 0).is_err()
            || limits.allocation(held, 0).is_err()
        {
            return false;
        }
        self.bitstream.extend_from_slice(&START_CODE);
        self.bitstream.extend_from_slice(nal);
        self.slice_offsets.push(offset);
        self.slices.push(kept);
        self.held = held;
        self.intra &= matches!(slice.kind(), SliceKind::I);
        true
    }

    /// Whether a slice's lists name a picture that isn't there: "no reference picture", or a
    /// frame inferred for a gap, which has no samples.
    pub(super) fn misses_references(&self, lists: &RefLists) -> bool {
        lists.l0.iter().chain(&lists.l1).any(|entry| match entry {
            None => true,
            Some(e) => self
                .picture
                .references
                .iter()
                .any(|r| r.slot == e.slot && r.non_existing),
        })
    }

    /// The job to decode the picture, once its slices are in; None when it has none, or the
    /// decoded picture buffer gave it what the format can't hold.
    pub(super) fn job(self) -> Option<Job> {
        let format = self.format;
        let slot = self.picture.slot;
        if self.slice_offsets.is_empty() || slot >= format.slots {
            return None;
        }
        let mut references: Vec<SlotReference> = Vec::new();
        for r in &self.picture.references {
            let taken = references.iter().any(|o| o.slot == r.slot);
            if r.slot == slot || r.slot >= format.slots || taken {
                return None;
            }
            references.push(SlotReference {
                slot: r.slot,
                info: reference_info(r),
            });
        }
        if references.len() > usize::from(format.references) {
            return None;
        }
        let first = &self.first;
        let order = counts(&self.picture.order);
        let long_term = own_long_term(first);
        let frame_num = u16::try_from(first.frame_num).unwrap_or(u16::MAX);
        Some(Job {
            format,
            picture: PictureInfo {
                sps_id: self.sps.seq_parameter_set_id,
                pps_id: self.pps.pic_parameter_set_id,
                idr: first.idr,
                reference: first.nal_ref_idc != 0,
                intra: self.intra,
                frame_num,
                idr_pic_id: first.idr_pic_id,
                order,
            },
            sps: self.sps,
            pps: self.pps,
            slot,
            setup: ReferenceInfo {
                frame_num: long_term.map_or(frame_num, |i| u16::try_from(i).unwrap_or(0)),
                order,
                long_term: long_term.is_some(),
                non_existing: false,
            },
            references,
            bitstream: self.bitstream,
            slice_offsets: self.slice_offsets,
            slices: self.slices,
        })
    }
}
