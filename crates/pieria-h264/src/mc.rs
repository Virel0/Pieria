//! Inter prediction samples (ITU-T H.264, 8.4.2): each block of a macroblock predicted from its
//! reference pictures at its vectors, luma at quarter samples through the 6-tap filter
//! (8.4.2.2.1), chroma at eighth samples bilinearly (8.4.2.2.2), then weighted (8.4.2.3).
//!
//! The vectors and references come from the picture's grids, so a macroblock is predicted in
//! blocks as large as its motion allows: the samples don't depend on how a block is split.

use crate::picture::{Current, held};
use crate::slice::{RefPic, Slice, parity};
use crate::store::View;
use crate::weights::{self, Weight, Weights};

pub(crate) mod interp;

use interp::Whole;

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

/// The luma and chroma predictions of a block from `view`.
fn fetch(view: View<'_>, f: Fetch, (l, cb, cr): (&mut [u8; 256], &mut [u8; 64], &mut [u8; 64])) {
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
    if let Some(([py, pcb, pcr], lines)) = whole {
        let plane = |data, width: usize| {
            let held = Whole {
                data,
                first: lines.0 * width,
                stride: lines.1 * width,
            };
            (lines_of(data, width, lines), Some(held))
        };
        interp::luma_lines(plane(py, size.0), size, (x, y), f.mv, (w, h), l);
        interp::chroma_lines(plane(pcb, cw), (cw, ch), at, f.mvc, csize, cb);
        interp::chroma_lines(plane(pcr, cw), (cw, ch), at, f.mvc, csize, cr);
    } else {
        let luma = (|y| view.luma(y), None);
        interp::luma_lines(luma, size, (x, y), f.mv, (w, h), l);
        let cb_lines = (|y| view.chroma(0, y), None);
        interp::chroma_lines(cb_lines, (cw, ch), at, f.mvc, csize, cb);
        let cr_lines = (|y| view.chroma(1, y), None);
        interp::chroma_lines(cr_lines, (cw, ch), at, f.mvc, csize, cr);
    }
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
    // The block's place in the picture it predicts from, and in the planes: a field
    // macroblock of an MBAFF frame predicts from fields, at its place in its field, and
    // writes its field's lines.
    let width = pic.planes.width;
    let (x, y, luma_at, chroma_at) = match s.mb_parity {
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
    };
    let current = s.mb_parity.or(parity(s.structure));
    let mut used = [None, None];
    for list in 0..2 {
        let r = refs.get(list).copied().unwrap_or(-1);
        let Some(rp) = s.reference(list, r) else {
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
            let mvc = chroma_vector(mv, current, &rp);
            let f = Fetch {
                at: (x, y),
                mv,
                mvc,
                size: (w, h),
            };
            fetch(view, f, (l, cb, cr));
        }
        if let Some(u) = used.get_mut(list) {
            *u = Some(rp);
        }
    }
    let [u0, u1] = used;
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
    let [l0, l1] = &p.luma;
    let wt = s.weights.of(0, wrefs, [u0.as_ref(), u1.as_ref()], poc);
    let [cb_wt, cr_wt] = chroma_weights(s, wt, wrefs, [u0.as_ref(), u1.as_ref()]);
    // The planes as held may start below the picture's top (`Planes::base`).
    let area = Area {
        at: held(luma_at.0, pic.planes.base(width, 16)),
        stride: luma_at.1,
        w,
        h,
    };
    put::<16>(&mut pic.planes.y, area, (l0, l1), used, wt.as_ref());
    let area = Area {
        at: held(chroma_at.0, pic.planes.base(width / 2, 8)),
        stride: chroma_at.1,
        w: w / 2,
        h: h / 2,
    };
    let [c0, c1] = &p.cb;
    put::<8>(&mut pic.planes.cb, area, (c0, c1), used, cb_wt.as_ref());
    let [c0, c1] = &p.cr;
    put::<8>(&mut pic.planes.cr, area, (c0, c1), used, cr_wt.as_ref());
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

/// Where a predicted block goes in a plane: its first sample, the distance between its lines,
/// and its size.
#[derive(Debug, Clone, Copy)]
struct Area {
    at: usize,
    stride: usize,
    w: usize,
    h: usize,
}

/// Writes the block's samples from predictions `p` of the lists `used`, whose rows are `P`
/// apart, weighted by `wt`: by the block's width, each case in a loop of its own over rows
/// whose size the compiler knows.
fn put<const P: usize>(
    plane: &mut [u8],
    a: Area,
    p: (&[u8], &[u8]),
    used: (bool, bool),
    wt: Option<&Weight>,
) {
    // Weights of `1 << log_wd` with no offsets, as implicit weights are for a B picture midway
    // between its references (32, 32), change nothing: `(2^L a + 2^L b + 2^L) >> (L + 1)` is
    // `(a + b + 1) >> 1`, and `(2^L a + 2^(L - 1)) >> L` is `a`.
    let plain = |w: &Weight| {
        let unit = 1i32.checked_shl(w.log_wd);
        let [w0, w1] = w.w;
        let [o0, o1] = w.o;
        let (first, second) = (unit == Some(w0) && o0 == 0, unit == Some(w1) && o1 == 0);
        match used {
            (true, true) => first && second,
            (true, false) => first,
            (false, true) => second,
            (false, false) => false,
        }
    };
    let wt = wt.filter(|w| !plain(w));
    match a.w {
        16 => put_w::<16, P>(plane, a, p, used, wt),
        8 => put_w::<8, P>(plane, a, p, used, wt),
        4 => put_w::<4, P>(plane, a, p, used, wt),
        _ => put_w::<2, P>(plane, a, p, used, wt),
    }
}

/// [`put`] for a block `W` samples wide.
#[inline(always)]
fn put_w<const W: usize, const P: usize>(
    plane: &mut [u8],
    a: Area,
    p: (&[u8], &[u8]),
    used: (bool, bool),
    wt: Option<&Weight>,
) {
    match (used, wt) {
        ((true, true), None) => each_row::<W, P>(plane, a, p, |dst, s0, s1| {
            for ((o, &x), &z) in dst.iter_mut().zip(s0).zip(s1) {
                *o = ((u16::from(x) + u16::from(z) + 1) >> 1) as u8;
            }
        }),
        ((true, true), Some(w)) => each_row::<W, P>(plane, a, p, |dst, s0, s1| {
            for ((o, &x), &z) in dst.iter_mut().zip(s0).zip(s1) {
                *o = weights::two(x, z, w);
            }
        }),
        ((true, false), Some(w)) => each_row::<W, P>(plane, a, p, |dst, s0, _| {
            for (o, &x) in dst.iter_mut().zip(s0) {
                *o = weights::one(x, w.w[0], w.o[0], w.log_wd);
            }
        }),
        ((false, true), Some(w)) => each_row::<W, P>(plane, a, p, |dst, _, s1| {
            for (o, &x) in dst.iter_mut().zip(s1) {
                *o = weights::one(x, w.w[1], w.o[1], w.log_wd);
            }
        }),
        ((false, true), None) => each_row::<W, P>(plane, a, p, |dst, _, s1| *dst = *s1),
        _ => each_row::<W, P>(plane, a, p, |dst, s0, _| *dst = *s0),
    }
}

/// Runs `f` on each line of area `a` of `plane`, `W` samples wide, with the same line of each
/// list's prediction, whose rows are `P` apart. The predictions' rows are taken as arrays and
/// the plane's lines a stride at a time from what is left of it, so a line costs two
/// comparisons with a length; `f` is compiled into each caller, so a line's work is not a call
/// through a pointer.
#[inline(always)]
fn each_row<const W: usize, const P: usize>(
    plane: &mut [u8],
    a: Area,
    (p0, p1): (&[u8], &[u8]),
    f: impl Fn(&mut [u8; W], &[u8; W], &[u8; W]),
) {
    let (rows0, rows1) = (p0.as_chunks::<P>().0, p1.as_chunks::<P>().0);
    let mut rest = plane.get_mut(a.at..).unwrap_or_default();
    for (r0, r1) in rows0.iter().zip(rows1).take(a.h) {
        let from = std::mem::take(&mut rest);
        let (Some(dst), Some(s0), Some(s1)) = (
            from.first_chunk_mut::<W>(),
            r0.first_chunk::<W>(),
            r1.first_chunk::<W>(),
        ) else {
            return;
        };
        f(dst, s0, s1);
        rest = from.get_mut(a.stride..).unwrap_or_default();
    }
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
