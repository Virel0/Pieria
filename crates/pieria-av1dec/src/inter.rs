//! Inter prediction (7.11.3): a block predicted from one or two reference frames at its
//! motion vectors, through the interpolation filters or a warp, the two predictions joined
//! by an average, by weights or by a mask, and neighbours' motion blended in over its edges.

use pieria_av1_tables::SUBPEL_FILTERS;

use crate::block::{Block, LOCALWARP, OBMC, compound};
use crate::consts::{imode, refs};
use crate::decoder::Stored;
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mv};
use crate::plane::Plane;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, clip1, round2, round2_signed};

mod compute;
mod masks;
mod obmc;
mod warp;

pub(crate) use masks::WedgeMasks;
pub(crate) use warp::Shear;

/// `REF_SCALE_SHIFT`, `SUBPEL_BITS` and `SCALE_SUBPEL_BITS`.
const REF_SCALE_SHIFT: u32 = 14;
const SUBPEL_BITS: u32 = 4;
const SCALE_SUBPEL_BITS: u32 = 10;
/// The most samples a prediction is across or down.
pub(crate) const MAX_SIDE: usize = 128;

/// `InterRound0`, `InterRound1` and `InterPostRound` (7.11.3.2), for 8 and 10 bits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rounding {
    pub(crate) round0: u32,
    pub(crate) round1: u32,
    pub(crate) post: u32,
}

impl Rounding {
    fn new(compound: bool) -> Self {
        let round1 = if compound { 7 } else { 11 };
        Self {
            round0: 3,
            round1,
            post: 14 - (3 + round1),
        }
    }
}

/// Where a prediction lies in its plane and how the plane is subsampled, with the last
/// sample of the reference plane each way.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geometry {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) sub_x: usize,
    pub(crate) sub_y: usize,
    pub(crate) last_x: usize,
    pub(crate) last_y: usize,
}

/// Where a block's prediction starts in a reference plane, in 1/1024 of a sample, and how
/// far a sample of the frame steps there (7.11.3.3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scaled {
    start_x: i64,
    start_y: i64,
    step_x: i64,
    step_y: i64,
}

impl FrameCtx<'_> {
    /// `xScale` and `yScale` for a reference of `size` (its upscaled width and its height).
    fn scales(&self, size: [usize; 2]) -> [i64; 2] {
        let frame = [
            self.hdr.size.frame_width as i64,
            self.hdr.size.frame_height as i64,
        ];
        [0, 1].map(|i| {
            let (reference, own) = (at(&size, i) as i64, at(&frame, i).max(1));
            ((reference << REF_SCALE_SHIFT) + own / 2) / own
        })
    }

    /// `is_scaled( refFrame )`.
    pub(crate) fn is_scaled(&self, reference: i8) -> bool {
        self.reference(reference)
            .is_some_and(|r| self.scales(r.size) != [1 << REF_SCALE_SHIFT; 2])
    }

    /// The motion vector scaling process: where the prediction of the block at (`x`, `y`) of
    /// plane `plane` starts in a reference of `size`, for vector `mv`.
    fn scale_mv(&self, plane: usize, size: [usize; 2], x: usize, y: usize, mv: Mv) -> Scaled {
        let [x_scale, y_scale] = self.scales(size);
        let (sub_x, sub_y) = self.sub(plane);
        let half = 1i64 << (SUBPEL_BITS - 1);
        let orig_x = ((x as i64) << SUBPEL_BITS) + ((2 * i64::from(mv[1])) >> sub_x) + half;
        let orig_y = ((y as i64) << SUBPEL_BITS) + ((2 * i64::from(mv[0])) >> sub_y) + half;
        let base_x = orig_x * x_scale - (half << REF_SCALE_SHIFT);
        let base_y = orig_y * y_scale - (half << REF_SCALE_SHIFT);
        let off = (1i64 << (SCALE_SUBPEL_BITS - SUBPEL_BITS)) / 2;
        let down = REF_SCALE_SHIFT + SUBPEL_BITS - SCALE_SUBPEL_BITS;
        Scaled {
            start_x: round2_signed(base_x, down) + off,
            start_y: round2_signed(base_y, down) + off,
            step_x: round2_signed(x_scale, REF_SCALE_SHIFT - SCALE_SUBPEL_BITS),
            step_y: round2_signed(y_scale, REF_SCALE_SHIFT - SCALE_SUBPEL_BITS),
        }
    }
}

/// The interpolation filter for a block `across` samples in the filter's direction.
fn filter_index(filter: u8, across: usize) -> usize {
    match (across <= 4, filter) {
        (true, 0 | 2) => 4,
        (true, 1) => 5,
        _ => usize::from(filter),
    }
}

/// The taps of interpolation filter `filter` at position `p`, in 1/1024 of a sample.
fn taps(filter: usize, p: i64) -> &'static [i16] {
    let at = (filter * 16 + ((p >> 6) & 15) as usize) * 8;
    SUBPEL_FILTERS.get(at..at + 8).unwrap_or_default()
}

/// The block inter prediction process (7.11.3.4): `pred`, `g.w` samples a row, takes the
/// block from `reference` at `at`, through the filters `filters` (vertical, horizontal).
pub(crate) fn block_inter(
    reference: &Plane,
    g: &Geometry,
    at: &Scaled,
    filters: [u8; 2],
    rounding: Rounding,
    work: &mut Vec<i32>,
    pred: &mut [i32],
) {
    let (w, h) = (g.w, g.h);
    let rows = ((((h as i64 - 1) * at.step_y + (1 << SCALE_SUBPEL_BITS) - 1) >> SCALE_SUBPEL_BITS)
        + 8)
    .clamp(8, 2 * MAX_SIDE as i64 + 16) as usize;
    work.clear();
    work.resize(rows * w, 0);
    let horizontal = filter_index(crate::util::at(&filters, 1), w);
    let last_y = g.last_y as i64;
    for (r, row) in work.chunks_exact_mut(w).enumerate() {
        let y = ((at.start_y >> 10) + r as i64 - 3).clamp(0, last_y) as usize;
        filter_row(
            reference.row(0, y, reference.width),
            g,
            at,
            horizontal,
            rounding,
            row,
        );
    }
    let vertical = filter_index(crate::util::at(&filters, 0), h);
    for (r, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
        let p = (at.start_y & 1023) + at.step_y * r as i64;
        let first = (p >> 10) as usize;
        // Tap by tap over whole rows, which the compiler turns into vector code.
        row.fill(0);
        for (t, &tap) in taps(vertical, p).iter().enumerate() {
            let line = work
                .get((first + t) * w..(first + t + 1) * w)
                .unwrap_or_default();
            for (out, &v) in row.iter_mut().zip(line) {
                *out += i32::from(tap) * v;
            }
        }
        for out in row.iter_mut() {
            *out = round2(*out, rounding.round1);
        }
    }
}

/// The horizontal filter over one row of a block: `row` from `line`, the reference's line.
fn filter_row(
    line: &[u16],
    g: &Geometry,
    at: &Scaled,
    horizontal: usize,
    rounding: Rounding,
    row: &mut [i32],
) {
    let last_x = g.last_x as i64;
    let first = (at.start_x >> 10) - 3;
    // A block at the reference's own scale that lies inside it: every sample takes the same
    // taps from the samples beside it, so the row is filtered tap by tap.
    let inside = at.step_x == 1 << 10 && first >= 0 && first + row.len() as i64 + 6 <= last_x;
    if inside && let Some(window) = line.get(first as usize..first as usize + row.len() + 7) {
        row.fill(0);
        for (t, &tap) in taps(horizontal, at.start_x).iter().enumerate() {
            for (out, &s) in row.iter_mut().zip(window.get(t..).unwrap_or_default()) {
                *out += i32::from(tap) * i32::from(s);
            }
        }
        for out in row.iter_mut() {
            *out = round2(*out, rounding.round0);
        }
        return;
    }
    for (c, out) in row.iter_mut().enumerate() {
        let p = at.start_x + at.step_x * c as i64;
        let mut s = 0i32;
        for (t, &tap) in taps(horizontal, p).iter().enumerate() {
            let x = ((p >> 10) + t as i64 - 3).clamp(0, last_x) as usize;
            s += i32::from(tap) * i32::from(crate::util::at(line, x));
        }
        *out = round2(s, rounding.round0);
    }
}

/// What `predict_inter` is called with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InterCall {
    pub(crate) plane: usize,
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
    /// Where the motion vector information to use lies, in 4x4 blocks.
    pub(crate) cand_row: usize,
    pub(crate) cand_col: usize,
}

impl<S: Symbols> Tile<'_, S> {
    /// The reference plane a prediction reads, and the reference's size: the frame being
    /// decoded for an intra block copy.
    fn reference_plane(
        &self,
        b: &Block,
        reference: i8,
        plane: usize,
    ) -> Option<(&Plane, [usize; 2])> {
        if b.use_intrabc {
            let size = [self.f.mi_cols * 4, self.f.mi_rows * 4];
            return Some((self.to.picture.planes.get(plane)?, size));
        }
        let r: &Stored = self.f.reference(reference)?;
        Some((r.picture.planes.get(plane)?, r.size))
    }

    /// The prediction of one reference list for `call`, into `pred`.
    fn predict_list(
        &mut self,
        b: &Block,
        call: &InterCall,
        list: usize,
        rounding: Rounding,
        pred: &mut [i32],
    ) {
        let cand = self.mi(call.cand_row, call.cand_col);
        let reference = at(&cand.ref_frame, list);
        let mv = at(&cand.mv, list);
        let (sub_x, sub_y) = self.f.sub(call.plane);
        let global = matches!(b.y_mode, imode::GLOBALMV | imode::GLOBAL_GLOBALMV);
        let gm_params = at(
            &self.f.hdr.global_motion.gm_params,
            reference.max(0) as usize,
        );
        let global_shear = (global && self.f.gm_type(reference) > 1)
            .then(|| warp::setup_shear(&gm_params))
            .flatten();
        let large = call.w >= 8 && call.h >= 8 && !self.f.hdr.force_integer_mv;
        let warped = if !large {
            None
        } else if let (LOCALWARP, Some(local)) = (b.motion_mode, b.local_warp) {
            self.to.tools.hit(Tool::LocalWarpUsed);
            Some(local)
        } else if let Some(shear) = global_shear.filter(|_| !self.f.is_scaled(reference)) {
            self.to.tools.hit(Tool::GlobalWarp);
            Some((gm_params, shear))
        } else {
            None
        };
        let mut work = std::mem::take(&mut self.work);
        if let Some((plane, size)) = self.reference_plane(b, reference, call.plane) {
            let g = Geometry {
                x: call.x,
                y: call.y,
                w: call.w,
                h: call.h,
                sub_x,
                sub_y,
                last_x: ((size[0] + sub_x) >> sub_x).saturating_sub(1),
                last_y: ((size[1] + sub_y) >> sub_y).saturating_sub(1),
            };
            if let Some((params, shear)) = warped {
                warp::block_warp(plane, &g, &params, &shear, rounding, pred);
            } else {
                // An intra block copy scales as from a frame of the frame's own size.
                let frame = [
                    self.f.hdr.size.frame_width as usize,
                    self.f.hdr.size.frame_height as usize,
                ];
                let scale_size = if b.use_intrabc { frame } else { size };
                let start = self.f.scale_mv(call.plane, scale_size, call.x, call.y, mv);
                block_inter(
                    plane,
                    &g,
                    &start,
                    cand.interp_filter,
                    rounding,
                    &mut work,
                    pred,
                );
            }
        } else {
            // A reference frame the stream never held predicts mid-grey.
            let grey = (1i32 << (self.f.bit_depth - 1)) << rounding.post;
            pred.iter_mut()
                .take(call.w * call.h)
                .for_each(|p| *p = grey);
        }
        self.work = work;
    }

    /// `predict_inter( plane, x, y, w, h, candRow, candCol )`.
    pub(crate) fn predict_inter(&mut self, b: &mut Block, call: &InterCall) {
        let cand = self.mi(call.cand_row, call.cand_col);
        let is_compound = cand.ref_frame[1] > refs::INTRA;
        let rounding = Rounding::new(is_compound);
        if call.plane == 0 && b.motion_mode == LOCALWARP && !b.warp_done {
            b.warp_done = true;
            b.local_warp = warp::warp_estimation(b, &b.warp)
                .and_then(|params| Some((params, warp::setup_shear(&params)?)));
        }
        let mut preds = std::mem::take(&mut self.preds);
        let [first, second] = &mut preds;
        self.predict_list(b, call, 0, rounding, first);
        if is_compound {
            self.predict_list(b, call, 1, rounding, second);
        }
        let n = call.w * call.h;
        let depth = self.f.bit_depth;
        let interintra = b.is_inter && b.ref_frame[1] == refs::INTRA;
        let kind = if !is_compound && !interintra {
            None
        } else {
            Some(b.compound_type)
        };
        match kind {
            None | Some(compound::AVERAGE) | Some(compound::DISTANCE) => {
                let (fwd, back, shift) = match kind {
                    None => (1, 0, 0),
                    Some(compound::AVERAGE) => (1, 1, 1 + rounding.post),
                    _ => {
                        self.to.tools.hit(Tool::CompoundDistance);
                        let [fwd, back] = self.f.distance_weights(cand.ref_frame);
                        (fwd, back, 4 + rounding.post)
                    }
                };
                if let Some(plane) = self.to.picture.planes.get_mut(call.plane) {
                    let rows = first.chunks_exact(call.w).zip(second.chunks_exact(call.w));
                    for (i, (p0, p1)) in rows.take(call.h).enumerate() {
                        let to = plane.row_mut(call.x, call.y + i, call.w);
                        for ((out, &a), &b) in to.iter_mut().zip(p0).zip(p1) {
                            *out = clip1(round2(fwd * a + back * b, shift), depth);
                        }
                    }
                }
            }
            Some(_) => {
                self.prepare_mask(b, call, &preds, n, rounding);
                self.mask_blend(b, call, &preds, rounding, interintra);
            }
        }
        self.preds = preds;
        if b.motion_mode == OBMC {
            self.overlapped_motion_compensation(b, call.plane, call.w, call.h);
        }
    }
}

#[cfg(test)]
mod tests;
