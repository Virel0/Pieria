//! Inter prediction (7.11.3): a block predicted from one or two reference frames at its
//! motion vectors, through the interpolation filters or a warp, the two predictions joined
//! by an average, by weights or by a mask, and neighbours' motion blended in over its edges.

use std::iter::repeat_n;

use pieria_av1_tables::SUBPEL_FILTERS;

use crate::block::{OBMC, compound};
use crate::consts::{imode, refs};
use crate::decoder::Stored;
use crate::finished::Finished;
use crate::painter::Painter;
use crate::picture::{Image, ImageView, Picture, of_either};
use crate::plane::{Lines, Sample};
use crate::simd::ahead;
use crate::tape::Plan;
use crate::tools::Tool;
use crate::util::{at, round2};
use filter::{BEFORE, From, MORE, Taps};

mod compute;
mod filter;
mod masks;
mod obmc;
mod scale;
mod warp;
mod whole;

pub(crate) use masks::WedgeMasks;
pub(crate) use scale::{Geometry, SCALE_SUBPEL_BITS, Scaled};
pub(crate) use warp::Warp;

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

/// The picture a prediction reads.
enum Source<'a> {
    /// The one being painted, for an intra block copy.
    Own(&'a Image),
    /// A reference frame's.
    Other(&'a Finished),
}

impl<'a> Source<'a> {
    /// The picture, its first `lines` luma lines there: waits for them.
    fn first(&self, lines: usize) -> ImageView<'a> {
        match self {
            Self::Own(image) => image.view(),
            Self::Other(finished) => finished.first(lines),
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
pub(crate) fn predict_block<'a, T: Sample>(
    reference: impl Into<Lines<'a, T>>,
    g: &Geometry,
    at: &Scaled,
    filters: [u8; 2],
    rounding: Rounding,
    work: &mut Work,
    pred: &mut [i16],
) {
    let reference = reference.into();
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
        // The first rows are read at once.
        let at = from.at + 2 * from.stride;
        ahead::rows(from.data, [at, g.w + MORE], from.stride, g.h + MORE - 2);
        filter::block(from, size, taps, rounding, &mut work.mids, pred);
    } else {
        let from = with_edges(reference, g, first, &mut work.edge);
        filter::block(from, size, taps, rounding, &mut work.mids, pred);
    }
}

/// The samples of a block from `first` (across, down) on, where the reference holds all that
/// its filters may read.
fn inside<'a, T: Sample>(
    reference: Lines<'a, T>,
    g: &Geometry,
    first: [i64; 2],
) -> Option<From<'a, T>> {
    let [x, y] = first.map(|first| usize::try_from(first).ok());
    let (x, y) = (x?, y?);
    let within = x + g.w + MORE <= (g.last_x + 1).min(reference.width)
        && y + g.h + MORE <= (g.last_y + 1).min(reference.height);
    within.then_some(From {
        data: reference.data,
        stride: reference.width,
        at: y * reference.width + x,
    })
}

/// The samples of a block that reads past the reference's edges, each held to them, copied
/// to `edge`.
fn with_edges<'a, T: Sample>(
    reference: Lines<'_, T>,
    g: &Geometry,
    [x, y]: [i64; 2],
    edge: &'a mut Vec<u16>,
) -> From<'a, u16> {
    let stride = g.w + MORE;
    edge.clear();
    let [last_x, last_y] = [g.last_x, g.last_y].map(|last| last as i64);
    // How many samples lie left of the reference, and how many of those after it are in it.
    let before = (-x).clamp(0, stride as i64) as usize;
    let held = (last_x + 1 - x.max(0)).clamp(0, (stride - before) as i64) as usize;
    let from = y.clamp(0, last_y) as usize * reference.width + x.clamp(0, last_x) as usize;
    ahead::rows(reference.data, [from, held], reference.width, g.h + MORE);
    for i in 0..(g.h + MORE) as i64 {
        let y = (y + i).clamp(0, last_y) as usize;
        // The samples at the reference's ends lie far from the block: they are only read for
        // a row that goes past them.
        let end = |x: usize| -> u16 { reference.get(x, y).into() };
        if before > 0 {
            edge.extend(repeat_n(end(0), before));
        }
        let row = reference.row(x.max(0) as usize, y, held);
        edge.extend(row.iter().map(|&s| Into::<u16>::into(s)));
        let whole = (i as usize + 1) * stride;
        if edge.len() < whole {
            edge.resize(whole, end(g.last_x));
        }
    }
    From {
        data: edge,
        stride,
        at: 0,
    }
}

/// [`predict_block`] from a reference of another size than the frame, a sample at a time.
fn scaled_block<T: Sample>(
    reference: Lines<'_, T>,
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

/// Writes a row of a block, `of` the numbers `first` and `second` have at each sample. Rows as
/// long as a block's come in pieces of a known length, which a register or a few hold.
#[inline(always)]
fn put_row<T: Sample>(to: &mut [T], [first, second]: [&[i16]; 2], of: impl Fn(i16, i16) -> T) {
    /// `N` samples at a time.
    #[inline(always)]
    fn pieces<T: Sample, const N: usize>(
        to: &mut [T],
        [first, second]: [&[i16]; 2],
        of: impl Fn(i16, i16) -> T,
    ) {
        let from = first.as_chunks::<N>().0.iter();
        let from = from.zip(second.as_chunks::<N>().0);
        for (to, (a, b)) in to.as_chunks_mut::<N>().0.iter_mut().zip(from) {
            *to = std::array::from_fn(|i| of(at(a, i), at(b, i)));
        }
    }
    match to.len() {
        len if len % 16 == 0 => pieces::<T, 16>(to, [first, second], of),
        len if len % 8 == 0 => pieces::<T, 8>(to, [first, second], of),
        len if len % 4 == 0 => pieces::<T, 4>(to, [first, second], of),
        _ => pieces::<T, 1>(to, [first, second], of),
    }
}

/// Writes the one prediction `pred` of the block `call` describes, each sample held to the
/// bit depth.
fn put_single<T: Sample>(to: &mut Picture<T>, call: &InterCall, pred: &[i16]) {
    let max = (1 << to.bit_depth) - 1;
    for (to, p) in to.block(call).zip(pred.chunks_exact(call.w)) {
        put_row(to, [p, p], |p, _| T::narrow(p.max(0).min(max)));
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
            put_row(to, [p0, p1], |a, b| {
                let half = (a & b) + ((a ^ b) >> 1);
                let mean = half.saturating_add(start) >> rounding.post;
                T::narrow(mean.max(0).min(max))
            });
        }
        return;
    }
    let shift = 4 + rounding.post;
    let start = ((1 << shift) >> 1) + 16 * rounding.bias;
    for (to, (p0, p1)) in rows {
        put_row(to, [p0, p1], |a, b| {
            let sum = fwd * i32::from(a) + back * i32::from(b) + start;
            T::new((sum >> shift).max(0).min(max.into()))
        });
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

impl Painter<'_> {
    /// The picture a prediction reads, and the reference's size: the frame being decoded for
    /// an intra block copy.
    fn reference_picture(&self, b: &Plan, reference: i8) -> Option<(Source<'_>, [usize; 2])> {
        if b.use_intrabc {
            let size = [self.f.mi_cols * 4, self.f.mi_rows * 4];
            return Some((Source::Own(self.picture), size));
        }
        let r: &Stored = self.f.reference(reference)?;
        Some((Source::Other(&r.picture), r.size()))
    }

    /// The prediction of one reference list for `call`, into `pred`.
    fn predict_list(
        &mut self,
        b: &Plan,
        warp: Option<Warp>,
        call: &InterCall,
        list: usize,
        rounding: Rounding,
        pred: &mut [i16],
    ) {
        let cand = self.mi(call.cand_row, call.cand_col);
        let reference = at(&cand.ref_frame, list);
        let mv = at(&cand.mv, list);
        let (sub_x, sub_y) = self.f.sub(call.plane);
        let global = matches!(
            usize::from(b.y_mode),
            imode::GLOBALMV | imode::GLOBAL_GLOBALMV
        );
        let gm_params = at(
            &self.f.hdr.global_motion.gm_params,
            reference.max(0) as usize,
        );
        let global_warp = (global && self.f.gm_type(reference) > 1)
            .then(|| Warp::of(gm_params))
            .flatten();
        let large = call.w >= 8 && call.h >= 8 && !self.f.hdr.force_integer_mv;
        let warped = if !large {
            None
        } else if warp.is_some() {
            self.tools.hit(Tool::LocalWarpUsed);
            warp
        } else {
            let global = global_warp.filter(|_| !self.f.is_scaled(reference));
            self.tools.hit_if(global.is_some(), Tool::GlobalWarp);
            global
        };
        let mut work = std::mem::take(&mut self.with.work);
        if let Some((picture, size)) = self.reference_picture(b, reference) {
            let g = Geometry::of(call, (sub_x, sub_y), size);
            // An intra block copy scales as from a frame of the frame's own size.
            let frame = [
                self.f.hdr.size.frame_width as usize,
                self.f.hdr.size.frame_height as usize,
            ];
            let scale_size = if b.use_intrabc { frame } else { size };
            let start = self.f.scale_mv(call.plane, scale_size, call.x, call.y, mv);
            let filters = cand.interp_filter;
            let rows = match &warped {
                Some(warp) => warp.reach(&g),
                None => start.reach(&g),
            };
            of_either!(picture.first(rows << sub_y), p => {
                match (p.planes.get(call.plane).copied(), warped) {
                    (Some(plane), Some(warp)) => {
                        warp::block_warp(plane, &g, &warp, rounding, pred);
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
        self.with.work = work;
    }

    /// `predict_inter( plane, x, y, w, h, candRow, candCol )`.
    pub(crate) fn predict_inter(&mut self, b: &Plan, warp: Option<Warp>, call: &InterCall) {
        let cand = self.mi(call.cand_row, call.cand_col);
        let is_compound = cand.ref_frame[1] > refs::INTRA;
        let rounding = Rounding::new(is_compound);
        let interintra = b.is_inter && b.ref_frame[1] == refs::INTRA;
        if !is_compound && !interintra && self.copy_whole(b, warp, call, &cand) {
            if b.motion_mode == OBMC {
                self.overlapped_motion_compensation(b, call.plane, call.w, call.h);
            }
            return;
        }
        let kind = if !is_compound && !interintra {
            None
        } else {
            Some(b.compound_type)
        };
        let weights = match kind {
            Some(compound::AVERAGE) => Some([8, 8]),
            Some(compound::DISTANCE) => {
                self.tools.hit(Tool::CompoundDistance);
                Some(self.f.distance_weights(cand.ref_frame))
            }
            _ => None,
        };
        let even = is_compound && weights.is_some_and(|[fwd, back]| fwd == back);
        if even && self.mean_whole(b, warp, call, &cand) {
            return;
        }
        let mut preds = std::mem::take(&mut self.with.preds);
        let [first, second] = &mut preds;
        self.predict_list(b, warp, call, 0, rounding, first);
        if is_compound {
            self.predict_list(b, warp, call, 1, rounding, second);
        }
        let n = call.w * call.h;
        match (kind, weights) {
            (None, _) => {
                of_either!(&mut *self.picture, p => put_single(p, call, first));
            }
            (_, Some(weights)) => {
                of_either!(&mut *self.picture, p => {
                    put_pair(p, call, [first, second], weights, rounding);
                });
            }
            _ => {
                self.prepare_mask(b, call, &preds, n, rounding);
                self.mask_blend(b, call, &preds, rounding, interintra);
            }
        }
        self.with.preds = preds;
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
