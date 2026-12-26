//! Inter prediction samples (ITU-T H.264, 8.4.2): each block of a macroblock predicted from its
//! reference pictures at its vectors, luma at quarter samples through the 6-tap filter
//! (8.4.2.2.1), chroma at eighth samples bilinearly (8.4.2.2.2), then weighted (8.4.2.3).
//!
//! The vectors and references come from the picture's grids, so a macroblock is predicted in
//! blocks as large as its motion allows: the samples don't depend on how a block is split.

use crate::mbtype::Shape;
use crate::picture::{Current, Split, held};
use crate::sample::{Kept, Nine, Ten};
use crate::simd;
use crate::slice::{RefPic, Slice, parity};
use crate::store::View;
use crate::weights::{Weight, Weights};

pub(crate) mod interp;
mod put;
mod whole;

use interp::Whole;
#[cfg(test)]
use put::put;
use put::{Area, plain, put_of};

/// Where a block is predicted from and to: its luma place in the picture, its luma vector and
/// chroma vector, and its luma size.
#[derive(Debug, Clone, Copy)]
struct Fetch {
    at: (usize, usize),
    mv: [i32; 2],
    mvc: [i32; 2],
    size: (usize, usize),
}

/// Where a block's samples go in the picture's planes, luma then chroma, for a prediction
/// that needs no weighting: `luma` and `chroma` say which of them may be written straight
/// from the reference.
struct Straight<'a, S> {
    planes: [&'a mut [S]; 3],
    areas: [Area; 2],
    luma: bool,
    chroma: [bool; 2],
}

/// Copies the square block `a` of a plane held whole (`held` and its `size`) from (`x`, `y`)
/// of it to `plane`, where the block lies inside the reference; says whether it did.
fn straight<S: Kept>(
    plane: &mut [S],
    a: Area,
    held: Whole<'_, S>,
    size: (usize, usize),
    at: (isize, isize),
) -> bool {
    // A block twice as wide as high, or twice as high as wide, is two squares.
    if a.w != a.h {
        let side = a.w.min(a.h);
        let (dx, dy) = if a.w > a.h { (side, 0) } else { (0, side) };
        let half = |plane: &mut [S], k: usize| {
            let part = Area {
                at: a.at + k * (dy * a.stride + dx),
                w: side,
                h: side,
                ..a
            };
            let from = (at.0 + (k * dx) as isize, at.1 + (k * dy) as isize);
            straight(plane, part, held, size, from)
        };
        return a.w.max(a.h) == 2 * side && half(plane, 0) && half(plane, 1);
    }
    let Some(src) = held.inside(size, at, (a.w, a.h)) else {
        return false;
    };
    match a.w {
        16 => simd::copy_of::<S, 16>(plane, a.at, a.stride, src),
        8 => simd::copy_of::<S, 8>(plane, a.at, a.stride, src),
        4 => simd::copy_of::<S, 4>(plane, a.at, a.stride, src),
        2 => simd::copy_of::<S, 2>(plane, a.at, a.stride, src),
        _ => false,
    }
}

/// The luma prediction of block `f` from `view` a line at a time: of a block that reaches past
/// the picture's edge, or of a picture woven from two fields.
#[cold]
#[inline(never)]
fn luma_apart<S: Kept>(view: View<'_>, f: Fetch, out: &mut [S; 256]) {
    let lines = (|y| view.luma(y), None);
    interp::luma_lines(lines, view.size(), f.at, f.mv, f.size, out);
}

/// [`luma_apart`] for both chroma components.
#[cold]
#[inline(never)]
fn chroma_apart<S: Kept>(view: View<'_>, f: Fetch, out: [&mut [S; 64]; 2]) {
    let (width, height) = view.size();
    let (at, size) = ((f.at.0 / 2, f.at.1 / 2), (f.size.0 / 2, f.size.1 / 2));
    for (comp, out) in out.into_iter().enumerate() {
        let lines = (|y| view.chroma(comp, y), None);
        interp::chroma_lines(lines, (width / 2, height / 2), at, f.mvc, size, out);
    }
}

/// The luma and chroma predictions of a block from `view`, into `l`, `cb` and `cr`; or, for a
/// plane `to` allows it for, at a whole-sample vector and with the reference's plane held
/// whole and the block inside it, straight into the picture. Says which planes were written
/// so, luma, Cb and Cr: their predictions are then not made.
fn fetch<S: Kept>(
    view: View<'_>,
    f: Fetch,
    (l, cb, cr): (&mut [S; 256], &mut [S; 64], &mut [S; 64]),
    to: Option<Straight<'_, S>>,
) -> [bool; 3] {
    let size = view.size();
    let (cw, ch) = (size.0 / 2, size.1 / 2);
    let (x, y) = f.at;
    let at = (x / 2, y / 2);
    let (w, h) = f.size;
    let csize = (w / 2, h / 2);
    // A picture held whole is read straight from its planes, a field of one every other line;
    // one published in rows, a row at a time.
    let whole = match view {
        View::Whole(fr) => fr.whole_planes().map(|p| (p, (0, 1))),
        View::Lines(fr, bottom) => fr.whole_planes().map(|p| (p, (usize::from(bottom), 2))),
        _ => None,
    };
    let mut done = [false; 3];
    let mut made = [false; 2];
    if let Some(([py, pcb, pcr], lines)) = whole {
        let held = |data, width: usize| Whole {
            data,
            first: lines.0 * width,
            stride: lines.1 * width,
        };
        if let Some(to) = to {
            let [dy, dcb, dcr] = to.planes;
            let [la, ca] = to.areas;
            if to.luma && f.mv[0] & 3 == 0 && f.mv[1] & 3 == 0 {
                let from = (
                    x as isize + (f.mv[0] >> 2) as isize,
                    y as isize + (f.mv[1] >> 2) as isize,
                );
                done[0] = straight(dy, la, held(py, size.0), size, from);
            }
            if f.mvc[0] & 7 == 0 && f.mvc[1] & 7 == 0 {
                let from = (
                    at.0 as isize + (f.mvc[0] >> 3) as isize,
                    at.1 as isize + (f.mvc[1] >> 3) as isize,
                );
                done[1] = to.chroma[0] && straight(dcb, ca, held(pcb, cw), (cw, ch), from);
                done[2] = to.chroma[1] && straight(dcr, ca, held(pcr, cw), (cw, ch), from);
            }
        }
        made[0] = done[0] || interp::luma_held(held(py, size.0), size, (x, y), f.mv, (w, h), l);
        made[1] = (done[1] && done[2]) || {
            let planes = [held(pcb, cw), held(pcr, cw)];
            interp::chroma_held(planes, (cw, ch), at, f.mvc, csize, [cb, cr])
        };
    }
    if !made[0] {
        luma_apart(view, f, l);
    }
    if !made[1] {
        chroma_apart(view, f, [cb, cr]);
    }
    done
}

/// The chroma vector of luma vector `mv` predicting a picture or macroblock of parity
/// `current` (None for a frame) from `reference` (8.4.1.4, table 8-10).
fn chroma_vector(mv: [i32; 2], current: Option<bool>, reference: &RefPic<'_>) -> [i32; 2] {
    match (current, reference.parity()) {
        (Some(true), Some(false)) => [mv[0], mv[1] + 2],
        (Some(false), Some(true)) => [mv[0], mv[1] - 2],
        _ => mv,
    }
}

/// The predictions of one block from each list it uses, before weighting.
#[derive(Debug)]
pub(crate) struct Preds<S> {
    luma: [[S; 256]; 2],
    cb: [[S; 64]; 2],
    cr: [[S; 64]; 2],
}

impl<S: Copy + Default> Default for Preds<S> {
    fn default() -> Self {
        Self {
            luma: [[S::default(); 256]; 2],
            cb: [[S::default(); 64]; 2],
            cr: [[S::default(); 64]; 2],
        }
    }
}

/// Room for a block's predictions, for the samples of the picture being decoded: kept from
/// macroblock to macroblock, each prediction writing the samples it then reads, as zeroing it for
/// each took longer than some macroblocks' prediction.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    pub(crate) eight: Option<Box<Preds<u8>>>,
    pub(crate) nine: Option<Box<Preds<Nine>>>,
    pub(crate) ten: Option<Box<Preds<Ten>>>,
}

/// A plane's first sample of a block and the distance between its lines.
type Lines = (usize, usize);

/// The place of the block at 4x4 block (`bx`, `by`) of the grid, in macroblock `mb`: in the
/// picture it predicts from (x, y), and in the luma and chroma planes. A field macroblock of
/// an MBAFF frame predicts from fields, at its place in its field, and writes its field's
/// lines.
// Always inlined, as `coeff_token` of `cavlc.rs` is and for the same reason.
#[inline(always)]
fn place(
    s: &Slice<'_>,
    pic: &Current,
    (mb, bx, by): (usize, usize, usize),
) -> (usize, usize, Lines, Lines) {
    let width = pic.planes.width;
    match s.mb_parity {
        Some(_) => {
            let (mx, my) = pic.column_row(mb);
            let (rx, ry) = (bx - 4 * mx, by - 4 * my);
            let ((l, ls), (c, cs)) = (pic.place(mb, width, 16), pic.place(mb, width / 2, 8));
            let at = (
                (l + 4 * ry * ls + 4 * rx, ls),
                (c + 2 * ry * cs + 2 * rx, cs),
            );
            (16 * mx + 4 * rx, 16 * (my / 2) + 4 * ry, at.0, at.1)
        }
        None => {
            let luma = ((4 * by) * width + 4 * bx, width);
            let chroma = ((2 * by) * (width / 2) + 2 * bx, width / 2);
            (4 * bx, 4 * by, luma, chroma)
        }
    }
}

/// The weights of luma, Cb and Cr for a block predicted from references `refs` of the lists,
/// the pictures `pics` where the lists have them: None for a plane they change nothing of. Those
/// the slice doesn't have settled are worked out into `own`.
fn weights_of<'w, S: Kept>(
    s: &'w Slice<'_>,
    refs: [i8; 2],
    pics: [Option<&RefPic<'_>>; 2],
    own: &'w mut [Option<Weight>; 3],
) -> [Option<&'w Weight>; 3] {
    let [r0, r1] = refs;
    let [p0, p1] = pics;
    let used = (p0.is_some(), p1.is_some());
    let work_out = || {
        // Explicit weights are by frame for field macroblocks (`refIdxL0WP`, 8-279).
        let wrefs = match s.mb_parity {
            Some(_) => refs.map(|r| r >> 1),
            None => refs,
        };
        let wt = s.weights.of(0, wrefs, pics, s.mb_poc());
        let [cb_wt, cr_wt] = chroma_weights(s, wt, wrefs, pics);
        [wt, cb_wt, cr_wt].map(|w| w.filter(|w| !plain(w, used)).map(Weight::at_depth::<S>))
    };
    // The slice has most blocks' weights settled, but for field macroblocks of MBAFF frames,
    // whose references are fields the slice's lists don't name.
    let settled = match (s.mb_parity, used) {
        (None, (true, true)) => s.settled.of(refs),
        (None, (true, false)) => s.settled.of([r0, -1]),
        (None, (false, true)) => s.settled.of([-1, r1]),
        _ => None,
    };
    debug_assert!(
        settled.is_none_or(|w| [w.copied(); 3] == work_out()),
        "weights settled"
    );
    if let Some(w) = settled {
        return [w; 3];
    }
    *own = work_out();
    own.each_ref().map(Option::as_ref)
}

/// Predicts the block of `w` x `h` luma samples at 4x4 block (`bx`, `by`) of the grid, in
/// macroblock `mb`.
fn block<S: Kept>(
    s: &Slice<'_>,
    pic: &mut Current,
    (mb, bx, by): (usize, usize, usize),
    (w, h): (usize, usize),
    p: &mut Preds<S>,
) {
    let w8 = pic.mbs_x * 2;
    let refs = pic
        .motion
        .refs
        .get((by / 2) * w8 + bx / 2)
        .copied()
        .unwrap_or([-1, -1]);
    let mvs = pic
        .motion
        .mv
        .get(by * pic.w4() + bx)
        .copied()
        .unwrap_or_default();
    let (x, y, luma_at, chroma_at) = place(s, pic, (mb, bx, by));
    let width = pic.planes.width;
    let current = s.mb_parity.or(parity(s.structure));
    let [r0, r1] = refs;
    // The lists' own entries, but for a field macroblock of an MBAFF frame, whose references are
    // fields of them.
    let fields = match s.mb_parity {
        Some(_) => [s.reference(0, r0), s.reference(1, r1)],
        None => [None; 2],
    };
    let named = |list: usize, r: i8| s.refs.get(list)?.get(usize::try_from(r).ok()?);
    let [u0, u1] = match s.mb_parity {
        Some(_) => fields.each_ref().map(Option::as_ref),
        None => [named(0, r0), named(1, r1)],
    };
    if u0.is_none() && u1.is_none() {
        return;
    }
    let used = (u0.is_some(), u1.is_some());
    let mut own = [None; 3];
    let weights = weights_of::<S>(s, refs, [u0, u1], &mut own);
    // The planes as held may start below the picture's top (`Planes::base`).
    let areas = [
        Area {
            at: held(luma_at.0, pic.planes.base(width, 16)),
            stride: luma_at.1,
            w,
            h,
        },
        Area {
            at: held(chroma_at.0, pic.planes.base(width / 2, 8)),
            stride: chroma_at.1,
            w: w / 2,
            h: h / 2,
        },
    ];
    // One prediction with no weights is the block's samples as they are: where it is the
    // reference's own samples too, they are copied with no prediction between.
    let alone = used.0 != used.1;
    let mut done = [false; 3];
    for (list, rp) in [u0, u1].into_iter().enumerate() {
        let Some(rp) = rp else {
            continue;
        };
        let mv = mvs
            .get(list)
            .map_or([0, 0], |m| [i32::from(m[0]), i32::from(m[1])]);
        let view = rp.view();
        // The rows the 6-tap filter reaches below the block, three past its last line, must
        // be finished in the reference; chroma's reach less far.
        let bottom = (y + h + 2) as isize + (mv[1] >> 2) as isize;
        view.wait_line(usize::try_from(bottom).unwrap_or(0));
        if let (Some(l), Some(cb), Some(cr)) =
            (p.luma.get_mut(list), p.cb.get_mut(list), p.cr.get_mut(list))
        {
            let mvc = chroma_vector(mv, current, rp);
            let f = Fetch {
                at: (x, y),
                mv,
                mvc,
                size: (w, h),
            };
            let [y, cb_plane, cr_plane] = S::planes_mut(&mut pic.planes);
            let to = alone.then_some(Straight {
                planes: [y, cb_plane, cr_plane],
                areas,
                luma: weights[0].is_none(),
                chroma: [weights[1].is_none(), weights[2].is_none()],
            });
            done = fetch(view, f, (l, cb, cr), to);
        }
    }
    let [to_y, to_cb, to_cr] = S::planes_mut(&mut pic.planes);
    let [l0, l1] = &p.luma;
    let [luma, chroma] = areas;
    let [wt, cb_wt, cr_wt] = weights;
    if !done[0] {
        put_of::<S, 16>(to_y, luma, (l0, l1), used, wt);
    }
    let [c0, c1] = &p.cb;
    if !done[1] {
        put_of::<S, 8>(to_cb, chroma, (c0, c1), used, cb_wt);
    }
    let [c0, c1] = &p.cr;
    if !done[2] {
        put_of::<S, 8>(to_cr, chroma, (c0, c1), used, cr_wt);
    }
}

/// The weights of Cb and of Cr for a block whose luma weights are `luma`, predicted from
/// references `r` of the lists, the pictures `refs`. Only explicit weights differ between the
/// planes: implicit ones, which take a division to work out, and the default serve the three.
fn chroma_weights(
    s: &Slice<'_>,
    luma: Option<Weight>,
    r: [i8; 2],
    refs: [Option<&RefPic<'_>>; 2],
) -> [Option<Weight>; 2] {
    let each = || [1, 2].map(|plane| s.weights.of(plane, r, refs, s.mb_poc()));
    let weights = match s.weights {
        Weights::Explicit(_) => each(),
        _ => [luma; 2],
    };
    debug_assert_eq!(
        weights,
        each(),
        "the chroma planes' weights, each worked out"
    );
    weights
}

/// Whether the `n` x `n` 4x4 blocks from block (`x`, `y`) of the grid, `n` 2 or 4 and the
/// place a multiple of it, share their vectors and references: each row of the vectors' grid
/// and of the references' compared as one slice with the first block's. None where the grids
/// don't hold them all.
fn one_motion(pic: &Current, (x, y): (usize, usize), n: usize) -> Option<bool> {
    let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
    let mv = pic.motion.mv.get(y * w4 + x)?;
    let refs = pic.motion.refs.get((y / 2) * w8 + x / 2)?;
    let mut same = true;
    for r in 0..n {
        let at = (y + r) * w4 + x;
        same &= pic.motion.mv.get(at..at + n)?.iter().all(|m| m == mv);
    }
    for r in 0..n / 2 {
        let at = (y / 2 + r) * w8 + x / 2;
        same &= pic
            .motion
            .refs
            .get(at..at + n / 2)?
            .iter()
            .all(|f| f == refs);
    }
    Some(same)
}

/// Forms the inter prediction of macroblock `mb` in the picture, from the motion in its grids.
/// `shape` is how the macroblock is split where its syntax said so: its partitions are then
/// predicted as they are, with no search of the grids for blocks that move as one.
pub(crate) fn predict<S: Kept>(s: &Slice<'_>, pic: &mut Current, mb: usize, shape: Option<Shape>) {
    let mut p = S::scratch(&mut pic.scratch).take().unwrap_or_default();
    macroblock(s, pic, mb, shape, &mut p);
    *S::scratch(&mut pic.scratch) = Some(p);
}

/// [`predict`] with room `p` for a block's predictions.
fn macroblock<S: Kept>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    shape: Option<Shape>,
    p: &mut Preds<S>,
) {
    let (ox, oy) = pic.first_block(mb);
    match shape {
        Some(Shape::Whole) => {
            if !whole::copied::<S>(s, pic, (ox, oy)) {
                block(s, pic, (mb, ox, oy), (16, 16), p);
            }
            return;
        }
        Some(Shape::Rows) => {
            block(s, pic, (mb, ox, oy), (16, 8), p);
            return block(s, pic, (mb, ox, oy + 2), (16, 8), p);
        }
        Some(Shape::Columns) => {
            block(s, pic, (mb, ox, oy), (8, 16), p);
            return block(s, pic, (mb, ox + 2, oy), (8, 16), p);
        }
        None => {}
    }
    let same = |pic: &Current, a: (usize, usize), b: (usize, usize)| {
        let w4 = pic.w4();
        let w8 = pic.mbs_x * 2;
        pic.motion.mv.get(a.1 * w4 + a.0) == pic.motion.mv.get(b.1 * w4 + b.0)
            && pic.motion.refs.get((a.1 / 2) * w8 + a.0 / 2)
                == pic.motion.refs.get((b.1 / 2) * w8 + b.0 / 2)
    };
    let all = one_motion(pic, (ox, oy), 4)
        .unwrap_or_else(|| (0..16).all(|i| same(pic, (ox, oy), (ox + i % 4, oy + i / 4))));
    if all {
        block(s, pic, (mb, ox, oy), (16, 16), p);
        return;
    }
    let eights = pic.mb(mb).split == Split::Eights;
    for b8 in 0..4 {
        let (bx, by) = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2));
        let whole = eights
            || one_motion(pic, (bx, by), 2).unwrap_or_else(|| {
                [(1, 0), (0, 1), (1, 1)]
                    .iter()
                    .all(|&(dx, dy)| same(pic, (bx, by), (bx + dx, by + dy)))
            });
        if whole {
            block(s, pic, (mb, bx, by), (8, 8), p);
        } else {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                block(s, pic, (mb, bx + dx, by + dy), (4, 4), p);
            }
        }
    }
}

#[cfg(test)]
mod tests;
