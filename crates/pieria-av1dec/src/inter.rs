//! Inter prediction (7.11.3): a block predicted from one or two reference frames at its
//! motion vectors, through the interpolation filters or a warp, the two predictions joined
//! by an average, by weights or by a mask, and neighbours' motion blended in over its edges.

use std::iter::repeat_n;

use pieria_av1_tables::SUBPEL_FILTERS;

use crate::block::{Block, LOCALWARP, OBMC, compound};
use crate::consts::{imode, refs};
use crate::decoder::Stored;
use crate::ec::Symbols;
use crate::frame::{FrameCtx, Mv};
use crate::picture::{Image, Picture, of_either};
use crate::plane::{Plane, Sample};
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, round2, round2_signed};
use filter::{BEFORE, From, MORE, Taps};

mod compute;
mod filter;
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
    /// What a prediction is held less by: [`BIAS`] for one of a compound's two.
    pub(crate) bias: i32,
}

/// What is taken from the predictions of a compound so that they fit 16 bits. The filters'
/// positive taps sum to at most 184 and their negative ones to -56 at least, so at 10 bits
/// they lie between -20,588 and 36,955; a warp's between -16,436 and 32,802.
pub(crate) const BIAS: i32 = 8192;

impl Rounding {
    fn new(compound: bool) -> Self {
        let round1 = if compound { 7 } else { 11 };
        Self {
            round0: 3,
            round1,
            post: 14 - (3 + round1),
            bias: if compound { BIAS } else { 0 },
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

/// What predictions are worked out in, kept from block to block.
#[derive(Debug, Default)]
pub(crate) struct Work {
    /// A block's samples between its two filters.
    mids: Vec<i16>,
    /// The samples of a block that reads past the reference's edges.
    edge: Vec<u16>,
}

/// The block inter prediction process (7.11.3.4): `pred`, `g.w` samples a row, takes the
/// block from `reference` at `at`, through the filters `filters` (vertical, horizontal), less
/// the bias of `rounding`.
pub(crate) fn predict_block<T: Sample>(
    reference: &Plane<T>,
    g: &Geometry,
    at: &Scaled,
    filters: [u8; 2],
    rounding: Rounding,
    work: &mut Work,
    pred: &mut [i16],
) {
    if (at.step_x, at.step_y) != (1 << SCALE_SUBPEL_BITS, 1 << SCALE_SUBPEL_BITS) {
        scaled_block(reference, g, at, filters, rounding, &mut work.mids, pred);
        return;
    }
    let position = |start: i64, filter: u8, across: usize| {
        let filter = filter_index(filter, across);
        let whole = (start >> 6) & 15 == 0;
        let taps = taps(filter, start).first_chunk().copied();
        taps.filter(|_| !whole).map(|taps| Taps { taps, filter })
    };
    let [vertical, horizontal] = filters;
    let taps = [
        position(at.start_y, vertical, g.h),
        position(at.start_x, horizontal, g.w),
    ];
    let first = [at.start_x, at.start_y].map(|start| (start >> SCALE_SUBPEL_BITS) - BEFORE as i64);
    let size = [g.w, g.h];
    if let Some(from) = inside(reference, g, first) {
        filter::block(from, size, taps, rounding, &mut work.mids, pred);
    } else {
        let from = with_edges(reference, g, first, &mut work.edge);
        filter::block(from, size, taps, rounding, &mut work.mids, pred);
    }
}

/// The samples of a block from `first` (across, down) on, where the reference holds all that
/// its filters may read.
fn inside<'a, T: Sample>(
    reference: &'a Plane<T>,
    g: &Geometry,
    first: [i64; 2],
) -> Option<From<'a, T>> {
    let [x, y] = first.map(|first| usize::try_from(first).ok());
    let (x, y) = (x?, y?);
    let within = x + g.w + MORE <= (g.last_x + 1).min(reference.width)
        && y + g.h + MORE <= (g.last_y + 1).min(reference.height);
    within.then_some(From {
        data: &reference.data,
        stride: reference.width,
        at: y * reference.width + x,
    })
}

/// The samples of a block that reads past the reference's edges, each held to them, copied
/// to `edge`.
fn with_edges<'a, T: Sample>(
    reference: &Plane<T>,
    g: &Geometry,
    [x, y]: [i64; 2],
    edge: &'a mut Vec<u16>,
) -> From<'a, u16> {
    let stride = g.w + MORE;
    edge.clear();
    let last_x = g.last_x as i64;
    // How many samples lie left of the reference, and how many of those after it are in it.
    let before = (-x).clamp(0, stride as i64) as usize;
    let held = (last_x + 1 - x.max(0)).clamp(0, (stride - before) as i64) as usize;
    for i in 0..(g.h + MORE) as i64 {
        let y = (y + i).clamp(0, g.last_y as i64) as usize;
        let ends: [u16; 2] = [0, g.last_x].map(|x| reference.get(x, y).into());
        let [first, last] = ends;
        edge.extend(repeat_n(first, before));
        let row = reference.row(x.max(0) as usize, y, held);
        edge.extend(row.iter().map(|&s| Into::<u16>::into(s)));
        edge.resize((i as usize + 1) * stride, last);
    }
    From {
        data: edge,
        stride,
        at: 0,
    }
}

/// [`predict_block`] from a reference of another size than the frame, a sample at a time.
fn scaled_block<T: Sample>(
    reference: &Plane<T>,
    g: &Geometry,
    at: &Scaled,
    filters: [u8; 2],
    rounding: Rounding,
    mids: &mut Vec<i16>,
    pred: &mut [i16],
) {
    let (w, h) = (g.w, g.h);
    let rows = ((((h as i64 - 1) * at.step_y + (1 << SCALE_SUBPEL_BITS) - 1) >> SCALE_SUBPEL_BITS)
        + 8)
    .clamp(8, 2 * MAX_SIDE as i64 + 16) as usize;
    mids.clear();
    mids.resize(rows * w, 0);
    let [vertical, horizontal] = filters;
    let (vertical, horizontal) = (filter_index(vertical, h), filter_index(horizontal, w));
    let (last_x, last_y) = (g.last_x as i64, g.last_y as i64);
    for (r, row) in mids.chunks_exact_mut(w).enumerate() {
        let y = ((at.start_y >> 10) + r as i64 - 3).clamp(0, last_y) as usize;
        let line = reference.row(0, y, reference.width);
        for (c, out) in row.iter_mut().enumerate() {
            let p = at.start_x + at.step_x * c as i64;
            let mut s = 0i32;
            for (t, &tap) in taps(horizontal, p).iter().enumerate() {
                let x = ((p >> 10) + t as i64 - 3).clamp(0, last_x) as usize;
                let sample: i32 = crate::util::at(line, x).into();
                s += i32::from(tap) * sample;
            }
            *out = round2(s, rounding.round0) as i16;
        }
    }
    for (r, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
        let p = (at.start_y & 1023) + at.step_y * r as i64;
        let first = (p >> 10) as usize;
        for (c, out) in row.iter_mut().enumerate() {
            let mut s = 0i32;
            for (t, &tap) in taps(vertical, p).iter().enumerate() {
                s += i32::from(tap) * i32::from(crate::util::at(mids, (first + t) * w + c));
            }
            *out = (round2(s, rounding.round1) - rounding.bias) as i16;
        }
    }
}

/// Writes the one prediction `pred` of the block `call` describes, each sample held to the
/// bit depth.
fn put_single<T: Sample>(to: &mut Picture<T>, call: &InterCall, pred: &[i16]) {
    let max = (1 << to.bit_depth) - 1;
    for (to, p) in to.block(call).zip(pred.chunks_exact(call.w)) {
        for (to, &p) in to.iter_mut().zip(p) {
            *to = T::narrow(p.max(0).min(max));
        }
    }
}

/// Writes the mean of a compound's two predictions by `weights`, which sum to 16.
fn put_pair<T: Sample>(
    to: &mut Picture<T>,
    call: &InterCall,
    [first, second]: [&[i16]; 2],
    [fwd, back]: [i32; 2],
    rounding: Rounding,
) {
    let max = (1 << to.bit_depth) - 1;
    let preds = first.chunks_exact(call.w).zip(second.chunks_exact(call.w));
    let rows = to.block(call).zip(preds);
    if fwd == back {
        // In 16 bits: half the sum of the two rounded down, which the last rounding takes no
        // notice of, and the bias given back. What saturates is past any sample.
        let start = (rounding.bias + ((1 << rounding.post) >> 1)) as i16;
        for (to, (p0, p1)) in rows {
            for ((to, &a), &b) in to.iter_mut().zip(p0).zip(p1) {
                let half = (a & b) + ((a ^ b) >> 1);
                let mean = half.saturating_add(start) >> rounding.post;
                *to = T::narrow(mean.max(0).min(max));
            }
        }
        return;
    }
    let shift = 4 + rounding.post;
    let start = ((1 << shift) >> 1) + 16 * rounding.bias;
    for (to, (p0, p1)) in rows {
        for ((to, &a), &b) in to.iter_mut().zip(p0).zip(p1) {
            let sum = fwd * i32::from(a) + back * i32::from(b) + start;
            *to = T::new((sum >> shift).max(0).min(max.into()));
        }
    }
}

impl<T: Sample> Picture<T> {
    /// The rows of the block `call` describes.
    fn block(&mut self, call: &InterCall) -> impl Iterator<Item = &mut [T]> {
        let plane = self.planes.get_mut(call.plane);
        plane
            .into_iter()
            .flat_map(|plane| plane.rows_mut(call.x, call.y, call.w, call.h))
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
    /// The picture a prediction reads, and the reference's size: the frame being decoded for
    /// an intra block copy.
    fn reference_picture(&self, b: &Block, reference: i8) -> Option<(&Image, [usize; 2])> {
        if b.use_intrabc {
            let size = [self.f.mi_cols * 4, self.f.mi_rows * 4];
            return Some((&*self.to.picture, size));
        }
        let r: &Stored = self.f.reference(reference)?;
        Some((&r.picture, r.size))
    }

    /// The prediction of one reference list for `call`, into `pred`.
    fn predict_list(
        &mut self,
        b: &Block,
        call: &InterCall,
        list: usize,
        rounding: Rounding,
        pred: &mut [i16],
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
        if let Some((picture, size)) = self.reference_picture(b, reference) {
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
            // An intra block copy scales as from a frame of the frame's own size.
            let frame = [
                self.f.hdr.size.frame_width as usize,
                self.f.hdr.size.frame_height as usize,
            ];
            let scale_size = if b.use_intrabc { frame } else { size };
            let start = self.f.scale_mv(call.plane, scale_size, call.x, call.y, mv);
            let filters = cand.interp_filter;
            of_either!(picture, p => {
                match (p.planes.get(call.plane), warped) {
                    (Some(plane), Some((params, shear))) => {
                        warp::block_warp(plane, &g, &params, &shear, rounding, pred);
                    }
                    (Some(plane), None) => {
                        predict_block(plane, &g, &start, filters, rounding, &mut work, pred);
                    }
                    (None, _) => {}
                }
            });
        } else {
            // A reference frame the stream never held predicts mid-grey.
            let grey = ((1 << (self.f.bit_depth - 1)) << rounding.post) - rounding.bias;
            let pred = pred.iter_mut().take(call.w * call.h);
            pred.for_each(|p| *p = grey as i16);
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
        let interintra = b.is_inter && b.ref_frame[1] == refs::INTRA;
        let kind = if !is_compound && !interintra {
            None
        } else {
            Some(b.compound_type)
        };
        match kind {
            None => {
                of_either!(&mut *self.to.picture, p => put_single(p, call, first));
            }
            Some(compound::AVERAGE) | Some(compound::DISTANCE) => {
                let weights = if kind == Some(compound::AVERAGE) {
                    [8, 8]
                } else {
                    self.to.tools.hit(Tool::CompoundDistance);
                    self.f.distance_weights(cand.ref_frame)
                };
                of_either!(&mut *self.to.picture, p => {
                    put_pair(p, call, [first, second], weights, rounding);
                });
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
use by_the_book::block_inter;

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
