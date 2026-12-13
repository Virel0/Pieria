//! Inter prediction samples (ITU-T H.264, 8.4.2): each block of a macroblock predicted from its
//! reference pictures at its vectors, luma at quarter samples through the 6-tap filter
//! (8.4.2.2.1), chroma at eighth samples bilinearly (8.4.2.2.2), then weighted (8.4.2.3).
//!
//! The vectors and references come from the picture's grids, so a macroblock is predicted in
//! blocks as large as its motion allows: the samples don't depend on how a block is split.

use crate::picture::{Current, Planes};
use crate::slice::Slice;
use crate::weights::{self, Weight};

/// A 6-tap filter's sum (8-241).
#[inline]
fn tap(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
    a - 5 * b + 20 * c + 20 * d - 5 * e + f
}

/// The reference samples around a luma block: `(w + 5) x (h + 5)` from two left of and above
/// its integer position, coordinates outside the picture moved to its nearest edge (8-239).
struct Window {
    data: [i32; 21 * 21],
    stride: usize,
}

impl Window {
    fn read(
        plane: &[u8],
        (pw, ph): (usize, usize),
        x0: isize,
        y0: isize,
        w: usize,
        h: usize,
    ) -> Self {
        let mut data = [0; 21 * 21];
        let stride = w + 5;
        let max_x = pw as isize - 1;
        let max_y = ph as isize - 1;
        for (r, row) in data.chunks_exact_mut(stride).take(h + 5).enumerate() {
            let y = (y0 + r as isize).clamp(0, max_y) as usize;
            let line = plane.get(y * pw..(y + 1) * pw).unwrap_or_default();
            let inside = x0 >= 0 && x0 + stride as isize <= pw as isize;
            if inside && let Some(src) = line.get(x0 as usize..x0 as usize + stride) {
                for (d, &s) in row.iter_mut().zip(src) {
                    *d = i32::from(s);
                }
                continue;
            }
            for (c, d) in row.iter_mut().enumerate() {
                let x = (x0 + c as isize).clamp(0, max_x) as usize;
                *d = line.get(x).map_or(0, |&s| i32::from(s));
            }
        }
        Self { data, stride }
    }

    /// The integer sample at (x, y) of the block, x and y from −2.
    #[inline]
    fn at(&self, x: isize, y: isize) -> i32 {
        let i = (y + 2) as usize * self.stride + (x + 2) as usize;
        self.data.get(i).copied().unwrap_or(0)
    }

    /// `b1`: the horizontal half-sample sum right of (x, y).
    #[inline]
    fn b1(&self, x: isize, y: isize) -> i32 {
        tap(
            self.at(x - 2, y),
            self.at(x - 1, y),
            self.at(x, y),
            self.at(x + 1, y),
            self.at(x + 2, y),
            self.at(x + 3, y),
        )
    }

    /// `h1`: the vertical half-sample sum below (x, y).
    #[inline]
    fn h1(&self, x: isize, y: isize) -> i32 {
        tap(
            self.at(x, y - 2),
            self.at(x, y - 1),
            self.at(x, y),
            self.at(x, y + 1),
            self.at(x, y + 2),
            self.at(x, y + 3),
        )
    }

    /// `j`, the centre half samples right of and below each sample of a `w` x `h` block, from
    /// the `b1` sums of the rows from two above to three below (8-245), by `16 * y + x`.
    fn centre(&self, w: usize, h: usize) -> [i32; 256] {
        let mut b1 = [0i32; 21 * 16];
        for (r, row) in b1
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .take(h + 5)
            .enumerate()
        {
            for (x, v) in row.iter_mut().take(w).enumerate() {
                *v = self.b1(x as isize, r as isize - 2);
            }
        }
        let at = |x: usize, r: usize| b1.get(r * 16 + x).copied().unwrap_or(0);
        let mut out = [0i32; 256];
        for y in 0..h {
            for x in 0..w {
                let j1 = tap(
                    at(x, y),
                    at(x, y + 1),
                    at(x, y + 2),
                    at(x, y + 3),
                    at(x, y + 4),
                    at(x, y + 5),
                );
                if let Some(o) = out.get_mut(y * 16 + x) {
                    *o = clip((j1 + 512) >> 10);
                }
            }
        }
        out
    }

    fn b(&self, x: isize, y: isize) -> i32 {
        clip((self.b1(x, y) + 16) >> 5)
    }

    fn h(&self, x: isize, y: isize) -> i32 {
        clip((self.h1(x, y) + 16) >> 5)
    }
}

#[inline]
fn clip(v: i32) -> i32 {
    v.clamp(0, 255)
}

/// The luma prediction of a `w` x `h` block at (`x`, `y`) of the picture moved by `mv`, in
/// quarter samples, from `refp` (8.4.2.2.1 and table 8-12).
fn luma(
    refp: &Planes,
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [u8; 256],
) {
    let xi = x as isize + (mv[0] >> 2) as isize;
    let yi = y as isize + (mv[1] >> 2) as isize;
    let (fx, fy) = (mv[0] & 3, mv[1] & 3);
    let win = Window::read(&refp.y, (refp.width, refp.height), xi - 2, yi - 2, w, h);
    let avg = |a: i32, b: i32| (a + b + 1) >> 1;
    let centre = if (fx == 2 && fy != 0) || (fy == 2 && fx != 0) {
        win.centre(w, h)
    } else {
        [0; 256]
    };
    let j_at = |i: isize, j: isize| {
        centre
            .get(j as usize * 16 + i as usize)
            .copied()
            .unwrap_or(0)
    };
    for yy in 0..h {
        for xx in 0..w {
            let (i, j) = (xx as isize, yy as isize);
            let v = match (fx, fy) {
                (0, 0) => win.at(i, j),
                (1, 0) => avg(win.at(i, j), win.b(i, j)),
                (2, 0) => win.b(i, j),
                (3, 0) => avg(win.at(i + 1, j), win.b(i, j)),
                (0, 1) => avg(win.at(i, j), win.h(i, j)),
                (0, 2) => win.h(i, j),
                (0, 3) => avg(win.at(i, j + 1), win.h(i, j)),
                (2, 2) => j_at(i, j),
                (2, 1) => avg(win.b(i, j), j_at(i, j)),
                (2, 3) => avg(win.b(i, j + 1), j_at(i, j)),
                (1, 2) => avg(win.h(i, j), j_at(i, j)),
                (3, 2) => avg(win.h(i + 1, j), j_at(i, j)),
                (1, 1) => avg(win.b(i, j), win.h(i, j)),
                (3, 1) => avg(win.b(i, j), win.h(i + 1, j)),
                (1, 3) => avg(win.h(i, j), win.b(i, j + 1)),
                _ => avg(win.h(i + 1, j), win.b(i, j + 1)),
            };
            if let Some(o) = out.get_mut(yy * 16 + xx) {
                *o = v as u8;
            }
        }
    }
}

/// The chroma prediction of a `w` x `h` chroma block at (`x`, `y`) of one chroma plane moved
/// by `mv`, in eighth samples (8.4.2.2.2).
fn chroma(
    plane: &[u8],
    (pw, ph): (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [u8; 64],
) {
    let xi = x as isize + (mv[0] >> 3) as isize;
    let yi = y as isize + (mv[1] >> 3) as isize;
    let (fx, fy) = (mv[0] & 7, mv[1] & 7);
    let sample = |sx: isize, sy: isize| {
        let sx = sx.clamp(0, pw as isize - 1) as usize;
        let sy = sy.clamp(0, ph as isize - 1) as usize;
        plane.get(sy * pw + sx).map_or(0, |&v| i32::from(v))
    };
    for yy in 0..h {
        for xx in 0..w {
            let (sx, sy) = (xi + xx as isize, yi + yy as isize);
            let v = ((8 - fx) * (8 - fy) * sample(sx, sy)
                + fx * (8 - fy) * sample(sx + 1, sy)
                + (8 - fx) * fy * sample(sx, sy + 1)
                + fx * fy * sample(sx + 1, sy + 1)
                + 32)
                >> 6;
            if let Some(o) = out.get_mut(yy * 8 + xx) {
                *o = v as u8;
            }
        }
    }
}

/// The predictions of one block from each list it uses, before weighting.
struct Preds {
    luma: [[u8; 256]; 2],
    cb: [[u8; 64]; 2],
    cr: [[u8; 64]; 2],
}

/// Predicts the block of `w` x `h` luma samples at 4x4 block (`bx`, `by`) of the grid.
fn block(
    s: &Slice<'_>,
    pic: &mut Current,
    (bx, by): (usize, usize),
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
    let (x, y) = (bx * 4, by * 4);
    let mut used = [None, None];
    for list in 0..2 {
        let r = refs.get(list).copied().unwrap_or(-1);
        let Some(rp) = s.reference(list, r) else {
            continue;
        };
        let mv = mvs
            .get(list)
            .map_or([0, 0], |m| [i32::from(m[0]), i32::from(m[1])]);
        let f = &rp.frame.planes;
        if let (Some(l), Some(cb), Some(cr)) =
            (p.luma.get_mut(list), p.cb.get_mut(list), p.cr.get_mut(list))
        {
            luma(f, (x, y), mv, (w, h), l);
            let size = (f.width / 2, f.height / 2);
            chroma(&f.cb, size, (x / 2, y / 2), mv, (w / 2, h / 2), cb);
            chroma(&f.cr, size, (x / 2, y / 2), mv, (w / 2, h / 2), cr);
        }
        if let Some(u) = used.get_mut(list) {
            *u = Some(rp);
        }
    }
    let [u0, u1] = used;
    if u0.is_none() && u1.is_none() {
        return;
    }
    let width = pic.planes.width;
    let used = (u0.is_some(), u1.is_some());
    let [l0, l1] = &p.luma;
    let wt = s.weights.of(0, refs, [u0, u1], s.poc);
    let area = Area {
        stride: width,
        x,
        y,
        w,
        h,
        pitch: 16,
    };
    put(&mut pic.planes.y, area, (l0, l1), used, wt.as_ref());
    let area = Area {
        stride: width / 2,
        x: x / 2,
        y: y / 2,
        w: w / 2,
        h: h / 2,
        pitch: 8,
    };
    let [c0, c1] = &p.cb;
    let wt = s.weights.of(1, refs, [u0, u1], s.poc);
    put(&mut pic.planes.cb, area, (c0, c1), used, wt.as_ref());
    let [c0, c1] = &p.cr;
    let wt = s.weights.of(2, refs, [u0, u1], s.poc);
    put(&mut pic.planes.cr, area, (c0, c1), used, wt.as_ref());
}

/// Where a predicted block goes in a plane: the plane's stride, the block's place and size,
/// and the distance between rows of its predictions.
#[derive(Debug, Clone, Copy)]
struct Area {
    stride: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    pitch: usize,
}

/// Writes the block's samples from predictions `p` of the lists `used`, weighted by `wt`.
fn put(plane: &mut [u8], a: Area, p: (&[u8], &[u8]), used: (bool, bool), wt: Option<&Weight>) {
    for yy in 0..a.h {
        let start = (a.y + yy) * a.stride + a.x;
        let Some(row) = plane.get_mut(start..start + a.w) else {
            continue;
        };
        let r0 = p.0.get(yy * a.pitch..).unwrap_or_default();
        let r1 = p.1.get(yy * a.pitch..).unwrap_or_default();
        for (xx, out) in row.iter_mut().enumerate() {
            let s0 = r0.get(xx).copied().unwrap_or(0);
            let s1 = r1.get(xx).copied().unwrap_or(0);
            *out = combine(s0, s1, used, wt);
        }
    }
}

/// One sample from the predictions of the lists used, weighted.
#[inline]
fn combine(a: u8, b: u8, used: (bool, bool), weight: Option<&Weight>) -> u8 {
    match (used, weight) {
        ((true, true), None) => ((u16::from(a) + u16::from(b) + 1) >> 1) as u8,
        ((true, true), Some(w)) => weights::two(a, b, w),
        ((true, false), Some(w)) => weights::one(a, w.w[0], w.o[0], w.log_wd),
        ((false, true), Some(w)) => weights::one(b, w.w[1], w.o[1], w.log_wd),
        ((false, true), None) => b,
        _ => a,
    }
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
    let all = (0..16).all(|i| same(pic, (ox, oy), (ox + i % 4, oy + i / 4)));
    if all {
        block(s, pic, (ox, oy), (16, 16), &mut p);
        return;
    }
    for b8 in 0..4 {
        let (bx, by) = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2));
        let whole = [(1, 0), (0, 1), (1, 1)]
            .iter()
            .all(|&(dx, dy)| same(pic, (bx, by), (bx + dx, by + dy)));
        if whole {
            block(s, pic, (bx, by), (8, 8), &mut p);
        } else {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                block(s, pic, (bx + dx, by + dy), (4, 4), &mut p);
            }
        }
    }
}
