//! A picture's life in the [`Decoder`]: begun with its first slice, given its slot and the
//! references it predicts from, its slices decoded into it, then concealed where no slice
//! reached, deblocked, stored and ended in the decoded picture buffer.

use std::sync::Arc;

use pieria_headers::h264::{Picture, Pps, SliceHeader, SliceKind as HeaderKind, Sps};
use pieria_headers::nal::rbsp;

use super::{Decoder, Sink};
use crate::bits::Bits;
use crate::error::{DecodeError, unsupported};
use crate::output::Crop;
use crate::picture::{Current, Kind, Motion, Planes};
use crate::slice::{self, RefPic, Slice, SliceKind};
use crate::store::Stored;
use crate::transform::LevelScales;
use crate::weights::Weights;
use crate::{deblock, inter};

/// The picture being decoded.
#[derive(Debug)]
pub(super) struct Pending {
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    slot: usize,
    poc: i32,
    id: i32,
    reference: bool,
    /// Slices decoded so far.
    slices: u32,
    crop: Crop,
    scales: Box<LevelScales>,
}

/// Refuses a sequence the decoder doesn't decode: profiles other than Baseline, Main and High,
/// chroma formats other than 4:2:0, and more than 8 bits.
fn check_format(sps: &Sps) -> Result<(), DecodeError> {
    match sps.profile_idc {
        66 | 77 | 100 => {}
        88 => return Err(unsupported("H.264 Extended profile")),
        110 => return Err(unsupported("H.264 High 10 profile")),
        122 => return Err(unsupported("H.264 High 4:2:2 profile")),
        244 | 44 => return Err(unsupported("H.264 High 4:4:4 profiles")),
        _ => {
            return Err(unsupported(
                "H.264 profiles other than Baseline, Main and High",
            ));
        }
    }
    match sps.chroma_format_idc {
        1 => {}
        0 => return Err(unsupported("H.264 monochrome (4:0:0)")),
        2 => return Err(unsupported("H.264 4:2:2")),
        _ => return Err(unsupported("H.264 4:4:4")),
    }
    if sps.bit_depth_luma_minus8 != 0 || sps.bit_depth_chroma_minus8 != 0 {
        return Err(unsupported("H.264 above 8 bits"));
    }
    Ok(())
}

/// Refuses slices of what the decoder doesn't decode: field pictures, MBAFF frames, and SP and
/// SI slices.
fn check_slice(sps: &Sps, slice: &SliceHeader) -> Result<(), DecodeError> {
    if slice.field_pic {
        return Err(unsupported("H.264 field pictures (PAFF)"));
    }
    if sps.mb_adaptive_frame_field {
        return Err(unsupported("H.264 MBAFF frames"));
    }
    if matches!(slice.kind(), HeaderKind::Sp | HeaderKind::Si) {
        return Err(unsupported("H.264 SP and SI slices"));
    }
    Ok(())
}

/// Refuses CABAC slices whose context tables aren't yet checked against a reference decoder:
/// `cabac_init_idc` 2, and 1 with the 8x8 transform.
fn check_contexts(pps: &Pps, slice: &SliceHeader) -> Result<(), DecodeError> {
    let inter = matches!(slice.kind(), HeaderKind::P | HeaderKind::B);
    let unchecked =
        slice.cabac_init_idc == 2 || (slice.cabac_init_idc == 1 && pps.transform_8x8_mode);
    if pps.entropy_coding_mode && inter && unchecked {
        return Err(unsupported(
            "H.264 CABAC with cabac_init_idc 2, or 1 with the 8x8 transform",
        ));
    }
    Ok(())
}

/// Whether `slice` is the first of a new picture after `last`, the last slice read (7.4.1.2.4),
/// in a sequence with order counts of type `order_type`.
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

/// The output rectangle of a sequence's pictures (7-19 to 7-22, 4:2:0 crop units).
fn crop_of(sps: &Sps) -> Crop {
    let (w, h) = sps.cropped_size();
    let [left, _, top, _] = sps.crop.unwrap_or([0; 4]);
    let unit_y = if sps.frame_mbs_only { 2 } else { 4 };
    [
        left as usize * 2,
        top as usize * unit_y,
        w as usize,
        h as usize,
    ]
}

impl Decoder {
    /// Takes a slice NAL unit.
    pub(super) fn slice(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some((sps, pps)) = self.sets_for(nal) else {
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        let Ok(header) = pieria_headers::h264::parse_slice_header(nal, &sps, &pps, &self.limits)
        else {
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        if header.redundant_pic_cnt > 0 {
            self.stats.redundant_slices += 1;
            return Ok(());
        }
        let order_type = sps.pic_order_cnt.idc();
        check_contexts(&pps, &header)?;
        let new = self
            .last
            .as_ref()
            .is_none_or(|last| starts_picture(last, &header, order_type));
        if new {
            self.end_picture(sink)?;
            self.begin_picture(sps, pps, &header, sink)?;
        } else {
            check_slice(&sps, &header)?;
        }
        self.last = Some(header.clone());
        self.decode_slice(nal, &header);
        Ok(())
    }

    /// Begins the picture whose first slice is `slice`, after checking the decoder decodes
    /// it; a picture the buffer refuses is left out.
    fn begin_picture(
        &mut self,
        sps: Arc<Sps>,
        pps: Arc<Pps>,
        slice: &SliceHeader,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        check_format(&sps)?;
        if pps.slice_groups.is_some() {
            return Err(unsupported(
                "H.264 slice groups (flexible macroblock ordering)",
            ));
        }
        check_slice(&sps, slice)?;
        let picture = match self.dpb.begin_picture(&sps, slice) {
            Ok(p) => p,
            Err(_) => {
                self.stats.dropped_pictures += 1;
                return Ok(());
            }
        };
        self.output(&picture.output, sink)?;
        let crop = crop_of(&sps);
        let slot = usize::from(picture.slot);
        self.prepare(&sps, slot, crop)?;
        self.conceal_gaps(&picture, crop);
        let scales = Box::new(LevelScales::new(&pps.scaling_lists(&sps)));
        if let Some(t) = self.tags.get_mut(slot) {
            *t = self.tag;
        }
        if let Some(d) = self.decoded.get_mut(slot) {
            *d = false;
        }
        self.current = Some(Pending {
            sps,
            pps,
            slot,
            poc: picture.order.picture(),
            id: self.next_id,
            reference: slice.nal_ref_idc != 0,
            slices: 0,
            crop,
            scales,
        });
        self.next_id = self.next_id.wrapping_add(1);
        Ok(())
    }

    /// Readies the grids and planes for a picture of `sps` in `slot`, reusing the planes of the
    /// picture that slot held where they fit.
    fn prepare(&mut self, sps: &Sps, slot: usize, crop: Crop) -> Result<(), DecodeError> {
        let mbs_x = sps.width_in_mbs() as usize;
        let mbs_y = sps.frame_height_in_mbs() as usize;
        let fits = |c: &Current| c.mbs_x == mbs_x && c.mbs_y == mbs_y;
        if !self.work.as_ref().is_some_and(fits) {
            self.work = Some(Current::new(mbs_x, mbs_y, &self.limits)?);
            self.stores.iter_mut().for_each(|s| *s = None);
        }
        let grey_fits = self
            .grey
            .as_ref()
            .is_some_and(|g| g.planes.width == mbs_x * 16 && g.planes.height == mbs_y * 16);
        if !grey_fits {
            self.grey = Some(Stored {
                planes: Planes::new(mbs_x, mbs_y, 128, &self.limits)?,
                motion: Motion::new(mbs_x * mbs_y, &self.limits)?,
                id: -2,
                poc: 0,
                crop,
            });
        }
        let old = self.stores.get_mut(slot).and_then(Option::take);
        let Some(work) = self.work.as_mut() else {
            return Ok(());
        };
        if work.planes.y.is_empty() {
            match old {
                Some(old) if old.planes.width == mbs_x * 16 && old.planes.height == mbs_y * 16 => {
                    work.planes = old.planes;
                    work.motion = old.motion;
                }
                _ => {
                    work.planes = Planes::new(mbs_x, mbs_y, 0, &self.limits)?;
                    work.motion = Motion::new(mbs_x * mbs_y, &self.limits)?;
                }
            }
        }
        work.reset();
        Ok(())
    }

    /// Fills each frame `picture` may refer to that was inferred for a gap in `frame_num` and
    /// not yet filled, from the last reference picture decoded, as lost pictures leave such
    /// gaps and later pictures refer to them.
    fn conceal_gaps(&mut self, picture: &Picture, crop: Crop) {
        for r in picture.references.iter().filter(|r| r.non_existing) {
            let slot = usize::from(r.slot);
            if self.concealed.get(slot) == Some(&Some(r.frame_num)) {
                continue;
            }
            let source = self
                .last_reference
                .and_then(|s| self.stores.get(s))
                .and_then(Option::as_ref)
                .or(self.grey.as_ref());
            let Some(source) = source else { continue };
            let filled = Stored {
                planes: source.planes.clone(),
                motion: self
                    .grey
                    .as_ref()
                    .map(|g| g.motion.clone())
                    .unwrap_or_default(),
                id: self.next_id,
                poc: r.order.picture(),
                crop,
            };
            self.next_id = self.next_id.wrapping_add(1);
            if let Some(s) = self.stores.get_mut(slot) {
                *s = Some(filled);
            }
            if let Some(c) = self.concealed.get_mut(slot) {
                *c = Some(r.frame_num);
            }
        }
    }

    /// Decodes one slice of the picture begun, if one was.
    fn decode_slice(&mut self, nal: &[u8], header: &SliceHeader) {
        let lists = self.dpb.lists(header).ok();
        let active = match header.kind() {
            HeaderKind::B => [
                header.num_ref_idx_l0_active_minus1,
                header.num_ref_idx_l1_active_minus1,
            ]
            .map(|n| usize::from(n) + 1),
            HeaderKind::P | HeaderKind::Sp => {
                [usize::from(header.num_ref_idx_l0_active_minus1) + 1, 0]
            }
            _ => [0, 0],
        };
        let Decoder {
            current,
            stores,
            grey,
            work,
            coeffs,
            stats,
            decoded,
            concealed,
            ..
        } = self;
        let (Some(p), Some(work), Some(grey)) = (current.as_mut(), work.as_mut(), grey.as_ref())
        else {
            return;
        };
        p.slices += 1;
        let mut missing = false;
        let mut refs = [Vec::new(), Vec::new()];
        for (list, (l, count)) in refs.iter_mut().zip([0, 1].into_iter().zip(active)) {
            for i in 0..count {
                let entry = lists.as_ref().and_then(|lists| {
                    let entries = if l == 0 { &lists.l0 } else { &lists.l1 };
                    entries.get(i).copied().flatten()
                });
                let found = entry.and_then(|e| {
                    let slot = usize::from(e.slot);
                    let usable = decoded.get(slot) == Some(&true)
                        || concealed.get(slot).is_some_and(Option::is_some);
                    let frame = stores.get(slot)?.as_ref().filter(|_| usable)?;
                    Some(RefPic {
                        frame,
                        poc: frame.poc,
                        long_term: e.long_term,
                    })
                });
                missing |= found.is_none();
                list.push(found.unwrap_or(RefPic {
                    frame: grey,
                    poc: 0,
                    long_term: false,
                }));
            }
        }
        stats.missing_references += u64::from(missing);
        let mut s = slice_context(p, header, refs);
        let data = rbsp(nal.get(1..).unwrap_or_default());
        let start = usize::try_from(header.header_bits.saturating_sub(8)).unwrap_or(usize::MAX);
        let bits = Bits::new(&data, start);
        let first = header.first_mb_in_slice as usize;
        let (_, result) = if p.pps.entropy_coding_mode {
            slice::cabac(&mut s, work, coeffs, bits, first)
        } else {
            slice::cavlc(&mut s, work, coeffs, bits, first)
        };
        if result.is_err() {
            stats.damaged_slices += 1;
        }
    }

    /// Ends the picture being decoded, if any: conceals the macroblocks no slice decoded,
    /// deblocks it, stores it, and hands on what the buffer puts out.
    pub(super) fn end_picture(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(p) = self.current.take() else {
            return Ok(());
        };
        let Some(work) = self.work.as_mut() else {
            return Ok(());
        };
        let source = self
            .last_reference
            .and_then(|s| self.stores.get(s))
            .and_then(Option::as_ref);
        self.stats.concealed_macroblocks += conceal(work, source);
        deblock::picture(work);
        let stored = Stored {
            planes: std::mem::take(&mut work.planes),
            motion: std::mem::take(&mut work.motion),
            id: p.id,
            poc: p.poc,
            crop: p.crop,
        };
        if let Some(s) = self.stores.get_mut(p.slot) {
            *s = Some(stored);
        }
        if let Some(c) = self.concealed.get_mut(p.slot) {
            *c = None;
        }
        self.stats.pictures += 1;
        match self.dpb.end_picture() {
            Ok(out) => {
                if let Some(d) = self.decoded.get_mut(p.slot) {
                    *d = true;
                }
                if p.reference {
                    self.last_reference = Some(p.slot);
                }
                self.output(&out, sink)
            }
            Err(_) => {
                self.stats.dropped_pictures += 1;
                Ok(())
            }
        }
    }
}

/// What a slice of picture `p` with header `h` shares among its macroblocks.
fn slice_context<'a>(p: &'a Pending, h: &SliceHeader, refs: [Vec<RefPic<'a>>; 2]) -> Slice<'a> {
    let kind = match h.kind() {
        HeaderKind::P | HeaderKind::Sp => SliceKind::P,
        HeaderKind::B => SliceKind::B,
        _ => SliceKind::I,
    };
    let weights = match (kind, &h.pred_weight_table) {
        (SliceKind::P | SliceKind::B, Some(table)) => Weights::Explicit(table.clone()),
        (SliceKind::B, None) if p.pps.weighted_bipred_idc == 2 => Weights::Implicit,
        _ => Weights::Default,
    };
    let qp = 26 + i32::from(p.pps.pic_init_qp_minus26) + i32::from(h.slice_qp_delta);
    Slice {
        kind,
        num: p.slices,
        qp,
        slice_qp: qp,
        cabac_init_idc: h.cabac_init_idc,
        constrained_intra: p.pps.constrained_intra_pred,
        transform_8x8_mode: p.pps.transform_8x8_mode,
        direct_8x8_inference: p.sps.direct_8x8_inference,
        direct_spatial: h.direct_spatial_mv_pred,
        chroma_offsets: [
            p.pps.chroma_qp_index_offset,
            p.pps.second_chroma_qp_index_offset,
        ],
        filter: (
            h.disable_deblocking_filter_idc,
            h.slice_alpha_c0_offset_div2.saturating_mul(2),
            h.slice_beta_offset_div2.saturating_mul(2),
        ),
        scales: &p.scales,
        refs,
        weights,
        poc: p.poc,
    }
}

/// Conceals every macroblock of `pic` no slice decoded: its samples from the same place in
/// `source`, the last reference picture, or mid-grey without one. Gives how many there were.
fn conceal(pic: &mut Current, source: Option<&Stored>) -> u64 {
    let mut count = 0;
    for mb in 0..pic.mbs.len() {
        if pic.mb(mb).kind != Kind::None {
            continue;
        }
        count += 1;
        inter::no_motion(pic, mb);
        let (mx, my) = (mb % pic.mbs_x, mb / pic.mbs_x);
        let w = pic.planes.width;
        let planes = [
            (&mut pic.planes.y, source.map(|s| &s.planes.y), w, 16),
            (&mut pic.planes.cb, source.map(|s| &s.planes.cb), w / 2, 8),
            (&mut pic.planes.cr, source.map(|s| &s.planes.cr), w / 2, 8),
        ];
        for (plane, from, stride, n) in planes {
            for row in 0..n {
                let at = (my * n + row) * stride + mx * n;
                let Some(dst) = plane.get_mut(at..at + n) else {
                    continue;
                };
                match from.and_then(|f| f.get(at..at + n)) {
                    Some(src) => dst.copy_from_slice(src),
                    None => dst.fill(128),
                }
            }
        }
    }
    count
}
