//! What stands in for the macroblocks of a picture no slice decoded: damage loses the rest of its
//! slice, so mostly a run of them.
//!
//! In a P or B picture each is predicted whole from one motion, chosen among those of the
//! macroblocks around it, those the last reference picture had in the same place, and none: the
//! one that leads to where the samples just outside the macroblock look most like those in this
//! picture. Only decoded macroblocks' samples are compared, as one concealed from the same
//! motion would always fit. With no decoded one beside it, it takes the last reference picture's
//! motion, or else its neighbour's. Elsewhere, and in MBAFF frames, a macroblock is copied from the
//! same place in the last reference picture.

use pieria_headers::h264::Structure;

use super::job::{Job, context};
use crate::inter;
use crate::mbtype::Shape;
use crate::picture::{Current, Kind, held};
use crate::sample::Kept;
use crate::slice::{Slice, SliceKind};
use crate::store::{Samples, View};
use crate::weights::dist_scale_factor;

/// Reference indices, −1 for none, and vectors, one of each list.
type Move = ([i8; 2], [[i16; 2]; 2]);

/// A place beside a macroblock, in macroblocks: across, then down.
type Side = (isize, isize);

/// How many lines or columns outside a macroblock are compared.
const DEPTH: usize = 2;

/// Conceals every macroblock of `pic`, `job`'s picture, no slice decoded: from motion where its
/// last slice that isn't an I slice has references, else by a copy from the last reference
/// picture, mid-grey without one. Gives how many there were.
pub(super) fn picture<S: Kept>(job: &Job, pic: &mut Current) -> u64 {
    let lost: Vec<usize> = (0..pic.mbs.len())
        .filter(|&mb| pic.mb(mb).kind == Kind::None)
        .collect();
    if lost.is_empty() {
        return 0;
    }
    let from = (job.conceal_from.as_ref()).map(|(s, structure)| s.view(*structure));
    if let Some(v) = from {
        v.wait_all();
    }
    let slices = (1..).zip(&job.slices);
    let slices: Vec<_> = slices.map(|(num, s)| context(job, s, num)).collect();
    let slice = slices.iter().rfind(|s| s.kind != SliceKind::I);
    if let Some(s) = slice.filter(|_| !pic.mbaff) {
        for r in s.refs.iter().flatten() {
            r.view().wait_all();
        }
        let mut moved = Moved {
            s,
            job,
            done: vec![false; pic.mbs.len()],
        };
        for &mb in &lost {
            pic.enter(mb);
            let Some((refs, mv)) = moved.choose::<S>(pic, mb) else {
                copied::<S>(pic, mb, from);
                continue;
            };
            let pics = [s.key(0, refs[0]), s.key(1, refs[1])];
            pic.set_motion(mb, refs, (mv, [[0; 2]; 2]), pics);
            inter::predict::<S>(s, pic, mb, Some(Shape::Whole));
            if let Some(done) = moved.done.get_mut(mb) {
                *done = true;
            }
        }
    } else {
        for &mb in &lost {
            if pic.mbaff {
                kind_of_pair(pic, mb);
            }
            copied::<S>(pic, mb, from);
        }
    }
    lost.len() as u64
}

/// Makes lost macroblock `mb` of an MBAFF frame a frame or field one: a pair whose other
/// macroblock was decoded keeps that one's kind, so the two cover the pair, and a pair neither
/// decoded is concealed as frame macroblocks.
fn kind_of_pair(pic: &mut Current, mb: usize) {
    let w = pic.mbs_x;
    let other = if (mb / w).is_multiple_of(2) {
        mb + w
    } else {
        mb - w
    };
    let o = pic.mb(other);
    let field = o.kind != Kind::None && o.field;
    if let Some(m) = pic.mbs.get_mut(mb) {
        m.field = field;
    }
}

/// Concealment from motion of the picture `job` holds.
struct Moved<'a> {
    /// The slice whose references it's from.
    s: &'a Slice<'a>,
    job: &'a Job,
    /// The macroblocks concealed so far.
    done: Vec<bool>,
}

impl Moved<'_> {
    /// The motion macroblock `mb` is concealed from; None where the slice has no references.
    fn choose<S: Kept>(&self, pic: &Current, mb: usize) -> Option<Move> {
        let decoded = |side| beside(pic, mb, side).filter(|&n| pic.mb(n).kind != Kind::None);
        let mut around = Vec::new();
        // The two blocks of each neighbour that touch it, then its corners' one each.
        for (side, blocks) in [
            ((0, -1), [(0, 3), (3, 3)]),
            ((-1, 0), [(3, 0), (3, 3)]),
            ((1, 0), [(0, 0), (0, 3)]),
            ((0, 1), [(0, 0), (3, 0)]),
            ((-1, -1), [(3, 3); 2]),
            ((1, -1), [(0, 3); 2]),
        ] {
            let done = |&n: &usize| self.done.get(n) == Some(&true);
            if let Some(n) = decoded(side).or(beside(pic, mb, side).filter(done)) {
                let (x, y) = pic.first_block(n);
                around.extend(blocks.map(|(bx, by)| motion(pic, x + bx, y + by)));
            }
        }
        let still = match self.s.kind {
            SliceKind::B => ([0, 0], [[0; 2]; 2]),
            _ => ([0, -1], [[0; 2]; 2]),
        };
        let mut before = self.before(pic, mb);
        // A neighbour of another slice may name references this one hasn't.
        let there = |m: &Move| {
            let (refs, _) = m;
            let has = |list: usize, r: i8| r < 0 || self.s.reference(list, r).is_some();
            refs.iter().any(|&r| r >= 0) && has(0, refs[0]) && has(1, refs[1])
        };
        let sides = [(0, -1), (-1, 0), (1, 0), (0, 1)].map(|side| decoded(side).map(|_| side));
        if sides.iter().all(Option::is_none) {
            before.extend(around);
            before.push(still);
            return before.into_iter().find(there);
        }
        let mut all: Vec<Move> = Vec::new();
        for m in around.into_iter().chain(before).chain([still]) {
            if there(&m) && !all.contains(&m) {
                all.push(m);
            }
        }
        let at = pic.column_row(mb);
        let sides: Vec<Side> = sides.into_iter().flatten().collect();
        all.into_iter()
            .min_by_key(|m| misfit::<S>(self.s, pic, at, &sides, m))
    }

    /// The motion of macroblock `mb`'s place in the last reference picture: in a P picture as if it
    /// went on the same way, in a B picture its part of the way, as temporal direct prediction has
    /// it (8.4.1.2.3).
    fn before(&self, pic: &Current, mb: usize) -> Vec<Move> {
        let Some((stored, Structure::Frame)) = &self.job.conceal_from else {
            return Vec::new();
        };
        let Samples::Frame(f) = &stored.samples else {
            return Vec::new();
        };
        if (f.mbs_x, f.mbs_y) != (pic.mbs_x, pic.mbs_y) {
            return Vec::new();
        }
        let first = |list: usize| self.s.refs.get(list)?.first().map(|r| r.poc);
        let scale = match (self.s.kind, first(0), first(1)) {
            (SliceKind::B, Some(p0), Some(p1)) => dist_scale_factor(self.s.poc, p0, p1),
            _ => None,
        };
        let (x, y) = pic.column_row(mb);
        let moving = f.corners(x, y).into_iter().filter(|(refs, _)| refs[0] >= 0);
        moving
            .filter_map(|(_, [mv, _])| match (self.s.kind, scale) {
                (SliceKind::B, None) => None,
                (SliceKind::B, Some(scale)) => {
                    let part = mv.map(|c| ((scale * i32::from(c) + 128) >> 8) as i16);
                    let rest = [part[0].wrapping_sub(mv[0]), part[1].wrapping_sub(mv[1])];
                    Some(([0, 0], [part, rest]))
                }
                _ => Some(([0, -1], [mv, [0; 2]])),
            })
            .collect()
    }
}

/// The macroblock on side `side` of `mb`, if the picture has it.
fn beside(pic: &Current, mb: usize, (dx, dy): Side) -> Option<usize> {
    let (x, y) = pic.column_row(mb);
    let (x, y) = (x.checked_add_signed(dx)?, y.checked_add_signed(dy)?);
    (x < pic.mbs_x && y < pic.mbs_y).then_some(y * pic.mbs_x + x)
}

/// The motion of 4x4 block (`x`, `y`) of the picture's grid.
fn motion(pic: &Current, x: usize, y: usize) -> Move {
    let refs = pic.motion.refs.get(y / 2 * pic.mbs_x * 2 + x / 2);
    let mv = pic.motion.mv.get(y * pic.w4() + x);
    (
        refs.copied().unwrap_or([-1; 2]),
        mv.copied().unwrap_or_default(),
    )
}

/// How far the luma samples just outside macroblock (`x`, `y`) on `sides` are from those where `m`
/// leads, to the nearest whole sample.
fn misfit<S: Kept>(
    s: &Slice<'_>,
    pic: &Current,
    (x, y): (usize, usize),
    sides: &[Side],
    (refs, mvs): &Move,
) -> u32 {
    let w = pic.planes.width;
    let base = pic.planes.base(w, 16);
    let [plane, ..] = S::planes(&pic.planes);
    let from = [0, 1].map(|list| {
        let r = refs.get(list).and_then(|&r| s.reference(list, r))?;
        let mv = mvs.get(list).copied().unwrap_or_default();
        Some((
            r.frame.view(r.structure),
            mv.map(|c| isize::from((c.saturating_add(2)) >> 2)),
        ))
    });
    let lead = |px: usize, py: usize| {
        let (mut sum, mut n) = (0, 0);
        for (view, mv) in from.iter().flatten() {
            let (vw, vh) = view.size();
            let cx = px.saturating_add_signed(mv[0]).min(vw.saturating_sub(1));
            let cy = py.saturating_add_signed(mv[1]).min(vh.saturating_sub(1));
            sum += view.luma::<S>(cy).get(cx).map_or(S::GREY, |v| v.int());
            n += 1;
        }
        (sum + n / 2) / n.max(1)
    };
    let (px, py) = (x * 16, y * 16);
    let mut total = 0u32;
    for &side in sides {
        let (xs, ys) = match side {
            (0, -1) => (px..px + 16, py - DEPTH..py),
            (0, _) => (px..px + 16, py + 16..py + 16 + DEPTH),
            (-1, _) => (px - DEPTH..px, py..py + 16),
            _ => (px + 16..px + 16 + DEPTH, py..py + 16),
        };
        for line in ys {
            for column in xs.clone() {
                let here = plane.get(held(line * w + column, base));
                let here = here.map_or(S::GREY, |v| v.int());
                total = total.saturating_add(here.abs_diff(lead(column, line)));
            }
        }
    }
    total
}

/// Covers macroblock `mb` with the samples from the same place in `from`, or mid-grey without one,
/// and gives it no motion.
fn copied<S: Kept>(pic: &mut Current, mb: usize, from: Option<View<'_>>) {
    inter::no_motion(pic, mb);
    pic.enter(mb);
    let w = pic.planes.width;
    // Where the macroblock's lines are: a field macroblock's are its field's.
    let places = [pic.place(mb, w, 16), pic.place(mb, w / 2, 8)];
    for comp in 0..3 {
        let ((first, step), n) = match comp {
            0 => (places[0], 16),
            _ => (places[1], 8),
        };
        let base = pic.planes.base(if comp == 0 { w } else { w / 2 }, n);
        let [y, cb, cr] = S::planes_mut(&mut pic.planes);
        let (plane, width) = match comp {
            0 => (y, w),
            1 => (cb, w / 2),
            _ => (cr, w / 2),
        };
        let x = first % width;
        for row in 0..n {
            let at = first + row * step;
            let y = at / width;
            let held = crate::picture::held(at, base);
            let Some(dst) = plane.get_mut(held..held + n) else {
                continue;
            };
            let line = from.map(|f| match comp {
                0 => f.luma(y),
                c => f.chroma(c - 1, y),
            });
            match line.and_then(|l| l.get(x..x + n)) {
                Some(src) => dst.copy_from_slice(src),
                None => dst.fill(S::of(S::GREY)),
            }
        }
    }
}
