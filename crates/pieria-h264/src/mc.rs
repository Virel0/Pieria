//! Inter prediction samples (ITU-T H.264, 8.4.2): each block of a macroblock predicted from its
//! reference pictures at its vectors, luma at quarter samples through the 6-tap filter
//! (8.4.2.2.1), chroma at eighth samples bilinearly (8.4.2.2.2), then weighted (8.4.2.3).
//!
//! The vectors and references come from the picture's grids, so a macroblock is predicted in
//! blocks as large as its motion allows: the samples don't depend on how a block is split.

use crate::picture::{Current, held};
use crate::simd;
use crate::slice::{RefPic, Slice, parity};
use crate::store::View;
use crate::weights::{Weight, Weights};

pub(crate) mod interp;
mod put;

use interp::{Onto, Whole};
#[cfg(test)]
use put::put;
use put::{Area, finish, left, plain};

/// The lines of a plane held whole, `width` apart, from line `first` every `step` lines.
fn lines_of<'a>(
    plane: &'a [u8],
    width: usize,
    (first, step): (usize, usize),
) -> impl Fn(usize) -> &'a [u8] {
    move |y| {
        let at = (first + y * step) * width;
        plane.get(at..at + width).unwrap_or_default()
    }
}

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
/// that needs no weighting: `may` says which of luma, Cb and Cr may be written straight from
/// the reference, and `mean` that what is written is the mean with the samples there, as for
/// the second of two predictions.
struct Straight<'a> {
    planes: [&'a mut [u8]; 3],
    areas: [Area; 2],
    may: [bool; 3],
    mean: bool,
}

/// Copies the square block `a` of a plane held whole (`held` and its `size`) from (`x`, `y`)
/// of it to `plane`, or where `mean` averages it with the samples there, where the block lies
/// inside the reference; says whether it did.
fn straight(
    plane: &mut [u8],
    (a, mean): (Area, bool),
    held: Whole<'_>,
    size: (usize, usize),
    at: (isize, isize),
) -> bool {
    if a.w != a.h {
        return false;
    }
    let Some(src) = held.inside(size, at, (a.w, a.h)) else {
        return false;
    };
    match (a.w, mean) {
        (16, false) => simd::copy::<16>(plane, a.at, a.stride, src),
        (8, false) => simd::copy::<8>(plane, a.at, a.stride, src),
        (4, false) => simd::copy::<4>(plane, a.at, a.stride, src),
        (2, false) => simd::copy::<2>(plane, a.at, a.stride, src),
        (16, true) => simd::copy_mean::<16>(plane, a.at, a.stride, src),
        (8, true) => simd::copy_mean::<8>(plane, a.at, a.stride, src),
        (4, true) => simd::copy_mean::<4>(plane, a.at, a.stride, src),
        (2, true) => simd::copy_mean::<2>(plane, a.at, a.stride, src),
        _ => false,
    }
}

/// The luma and chroma predictions of a block from `view`, into `l`, `cb` and `cr`; or, for a
/// plane `to` allows it for and with the reference's planes held whole, worked out straight
/// into the picture: copied where the vector is of whole samples and the block inside the
/// reference, else filtered from the reference's rows to the picture's. Says which planes
/// were written so, luma, Cb and Cr: their predictions are then not made.
fn fetch(
    view: View<'_>,
    f: Fetch,
    (l, cb, cr): (&mut [u8; 256], &mut [u8; 64], &mut [u8; 64]),
    to: Option<Straight<'_>>,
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
    if let Some(([py, pcb, pcr], lines)) = whole {
        let held = |data, width: usize| Whole {
            data,
            first: lines.0 * width,
            stride: lines.1 * width,
        };
        let plane = |data, width: usize| (lines_of(data, width, lines), Some(held(data, width)));
        if let Some(to) = to.filter(|_| w == h) {
            let [dy, dcb, dcr] = to.planes;
            let [la, ca] = to.areas;
            if to.may[0] {
                let from = (
                    x as isize + (f.mv[0] >> 2) as isize,
                    y as isize + (f.mv[1] >> 2) as isize,
                );
                done[0] = (f.mv[0] & 3 == 0 && f.mv[1] & 3 == 0)
                    && straight(dy, (la, to.mean), held(py, size.0), size, from);
                if !done[0] {
                    let onto = Onto {
                        plane: dy,
                        at: (la.at, la.stride),
                        mean: to.mean,
                    };
                    done[0] = interp::luma_straight(plane(py, size.0), size, (x, y), f.mv, w, onto);
                }
            }
            let whole_samples = f.mvc[0] & 7 == 0 && f.mvc[1] & 7 == 0;
            let ca_mean = (ca, to.mean);
            let from = (
                at.0 as isize + (f.mvc[0] >> 3) as isize,
                at.1 as isize + (f.mvc[1] >> 3) as isize,
            );
            // Each component by itself: in a loop over the two, the compiler works out every
            // width's checks ahead of it, for blocks that use none of them.
            if to.may[1] {
                done[1] = (whole_samples && straight(dcb, ca_mean, held(pcb, cw), (cw, ch), from))
                    || interp::chroma_straight(
                        plane(pcb, cw),
                        (cw, ch),
                        at,
                        f.mvc,
                        ca.w,
                        Onto {
                            plane: dcb,
                            at: (ca.at, ca.stride),
                            mean: to.mean,
                        },
                    );
            }
            if to.may[2] {
                done[2] = (whole_samples && straight(dcr, ca_mean, held(pcr, cw), (cw, ch), from))
                    || interp::chroma_straight(
                        plane(pcr, cw),
                        (cw, ch),
                        at,
                        f.mvc,
                        ca.w,
                        Onto {
                            plane: dcr,
                            at: (ca.at, ca.stride),
                            mean: to.mean,
                        },
                    );
            }
        }
        if !done[0] {
            interp::luma_lines(plane(py, size.0), size, (x, y), f.mv, (w, h), l);
        }
        if !done[1] {
            interp::chroma_lines(plane(pcb, cw), (cw, ch), at, f.mvc, csize, cb);
        }
        if !done[2] {
            interp::chroma_lines(plane(pcr, cw), (cw, ch), at, f.mvc, csize, cr);
        }
    } else {
        let luma = (|y| view.luma(y), None);
        interp::luma_lines(luma, size, (x, y), f.mv, (w, h), l);
        let cb_lines = (|y| view.chroma(0, y), None);
        interp::chroma_lines(cb_lines, (cw, ch), at, f.mvc, csize, cb);
        let cr_lines = (|y| view.chroma(1, y), None);
        interp::chroma_lines(cr_lines, (cw, ch), at, f.mvc, csize, cr);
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
struct Preds {
    luma: [[u8; 256]; 2],
    cb: [[u8; 64]; 2],
    cr: [[u8; 64]; 2],
}

/// A plane's first sample of a block and the distance between its lines.
type Lines = (usize, usize);

/// The place of the block at 4x4 block (`bx`, `by`) of the grid, in macroblock `mb`: in the
/// picture it predicts from (x, y), and in the luma and chroma planes. A field macroblock of
/// an MBAFF frame predicts from fields, at its place in its field, and writes its field's
/// lines.
fn place(
    s: &Slice<'_>,
    pic: &Current,
    (mb, bx, by): (usize, usize, usize),
) -> (usize, usize, Lines, Lines) {
    let width = pic.planes.width;
    match s.mb_parity {
        Some(_) => {
            let (mx, my) = (mb % pic.mbs_x, mb / pic.mbs_x);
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

/// Predicts the block of `w` x `h` luma samples at 4x4 block (`bx`, `by`) of the grid, in
/// macroblock `mb`.
fn block(
    s: &Slice<'_>,
    pic: &mut Current,
    (mb, bx, by): (usize, usize, usize),
    (w, h): (usize, usize),
    p: &mut Preds,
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
    let (u0, u1) = (s.reference(0, r0), s.reference(1, r1));
    if u0.is_none() && u1.is_none() {
        return;
    }
    // Explicit weights are by frame for field macroblocks (`refIdxL0WP`, 8-279).
    let wrefs = match s.mb_parity {
        Some(_) => refs.map(|r| r >> 1),
        None => refs,
    };
    let poc = s.mb_poc();
    let used = (u0.is_some(), u1.is_some());
    // The default weights, the commonest, need no working out; and weights that change
    // nothing ([`plain`]) are dropped, each plane's by itself.
    let weights = if matches!(s.weights, Weights::Default) {
        [None; 3]
    } else {
        let wt = s.weights.of(0, wrefs, [u0.as_ref(), u1.as_ref()], poc);
        let [cb_wt, cr_wt] = chroma_weights(s, wt, wrefs, [u0.as_ref(), u1.as_ref()]);
        let kept = |w: Option<Weight>| w.filter(|w| !plain(w, used));
        [kept(wt), kept(cb_wt), kept(cr_wt)]
    };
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
    // A prediction with no weights is written straight to the picture where it can be, and
    // the second of two averaged with the first there: only over a first written so.
    let mut done = [[false; 3]; 2];
    let [wt, cb_wt, cr_wt] = &weights;
    let mut may = [wt.is_none(), cb_wt.is_none(), cr_wt.is_none()];
    let mut mean = false;
    for (list, rp) in [&u0, &u1].into_iter().enumerate() {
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
        if let (Some(l), Some(cb), Some(cr), Some(d)) = (
            p.luma.get_mut(list),
            p.cb.get_mut(list),
            p.cr.get_mut(list),
            done.get_mut(list),
        ) {
            let mvc = chroma_vector(mv, current, rp);
            let f = Fetch {
                at: (x, y),
                mv,
                mvc,
                size: (w, h),
            };
            let to = Straight {
                planes: [&mut pic.planes.y, &mut pic.planes.cb, &mut pic.planes.cr],
                areas,
                may,
                mean,
            };
            *d = fetch(view, f, (l, cb, cr), Some(to));
            (may, mean) = (*d, true);
        }
    }
    rest(pic, p, areas, used, (&weights, done));
}

/// Writes what the lists' predictions `done` straight to the picture left of a block: the
/// planes predicted into `p`, weighted by `weights` or averaged ([`finish`]).
fn rest(
    pic: &mut Current,
    p: &Preds,
    [luma, chroma]: [Area; 2],
    used: (bool, bool),
    (weights, [d0, d1]): (&[Option<Weight>; 3], [[bool; 3]; 2]),
) {
    let [wt, cb_wt, cr_wt] = weights;
    let did = |i: usize| (d0.get(i) == Some(&true), d1.get(i) == Some(&true));
    let [l0, l1] = &p.luma;
    if left(used, did(0)) {
        let rest = (wt.as_ref(), did(0));
        finish::<16>(&mut pic.planes.y, luma, (l0, l1), used, rest);
    }
    let [c0, c1] = &p.cb;
    if left(used, did(1)) {
        let rest = (cb_wt.as_ref(), did(1));
        finish::<8>(&mut pic.planes.cb, chroma, (c0, c1), used, rest);
    }
    let [c0, c1] = &p.cr;
    if left(used, did(2)) {
        let rest = (cr_wt.as_ref(), did(2));
        finish::<8>(&mut pic.planes.cr, chroma, (c0, c1), used, rest);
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
pub(crate) fn predict(s: &Slice<'_>, pic: &mut Current, mb: usize) {
    let (ox, oy) = ((mb % pic.mbs_x) * 4, (mb / pic.mbs_x) * 4);
    let mut p = Preds {
        luma: [[0; 256]; 2],
        cb: [[0; 64]; 2],
        cr: [[0; 64]; 2],
    };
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
        block(s, pic, (mb, ox, oy), (16, 16), &mut p);
        return;
    }
    for b8 in 0..4 {
        let (bx, by) = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2));
        let whole = one_motion(pic, (bx, by), 2).unwrap_or_else(|| {
            [(1, 0), (0, 1), (1, 1)]
                .iter()
                .all(|&(dx, dy)| same(pic, (bx, by), (bx + dx, by + dy)))
        });
        if whole {
            block(s, pic, (mb, bx, by), (8, 8), &mut p);
        } else {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                block(s, pic, (mb, bx + dx, by + dy), (4, 4), &mut p);
            }
        }
    }
}

#[cfg(test)]
mod tests;
