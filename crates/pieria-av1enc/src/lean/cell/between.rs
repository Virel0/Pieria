//! A superblock of a frame shown between the two it predicts from: each square is searched
//! in both, and predicted from the one before, the one after, or the mean of the two.

use super::{Hints, Search};
use crate::coarse::Coarse;
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Inter, Mv, Node, Refs, Second, inter_mode};
use crate::lean::field::Field;
use crate::lean::motion;
use crate::lean::planes::{Frame, Plane};
use crate::lean::sample::Sample;
use crate::motion::{APART_LIMIT, Spot, bounds};
use crate::mvcode;
use crate::mvstack;
use crate::search::LIVE_REFINE;
use crate::search::inter::Candidate;
use crate::search::retry::Retry;

/// The frame shown after the one in hand.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Back<'a, T> {
    /// Its reconstruction.
    pub(crate) reference: &'a Frame<T>,
    /// The small copies of its luma plane.
    pub(crate) coarse: &'a Coarse,
}

/// Where the block at `x`, `y` of `plane` moved by `mv`, to whole or half samples, lies: the
/// samples from its first on, how far apart its rows are, and how far after each sample the
/// one it is averaged with is, 0 for a whole vector.
fn lies<T: Sample>(plane: &Plane<T>, (x, y): (usize, usize), mv: Mv) -> (&[T], usize, usize) {
    let from = plane.from(
        x as i64 + i64::from(mv[1] >> 3),
        y as i64 + i64::from(mv[0] >> 3),
    );
    let stride = plane.stride();
    let other = usize::from(mv[1] & 4 != 0) + usize::from(mv[0] & 4 != 0) * stride;
    (from, stride, other)
}

/// The `n` × `n` block at `x`, `y` of `plane` moved by `mv`, to whole or half samples as
/// the motion search reads them, into `out` by rows.
fn near<T: Sample>(plane: &Plane<T>, (x, y, n): (usize, usize, usize), mv: Mv, out: &mut [T]) {
    let (from, stride, other) = lies(plane, (x, y), mv);
    for (i, line) in out.chunks_mut(n).take(n).enumerate() {
        let a = from.get(i * stride..i * stride + n).unwrap_or(&[]);
        if other == 0 {
            line.iter_mut().zip(a).for_each(|(d, &a)| *d = a);
            continue;
        }
        let b = from.get(i * stride + other..i * stride + other + n);
        for (d, (&a, &b)) in line.iter_mut().zip(a.iter().zip(b.unwrap_or(&[]))) {
            *d = T::of((Into::<u16>::into(a) + Into::<u16>::into(b)).div_ceil(2));
        }
    }
}

/// A guess at the bits of a block that takes both frames with the stack's first vectors.
const NEAREST_BITS: f64 = 0.5;

/// What a frame's blocks may start from: how the blocks of the frames it predicts from
/// moved, and how far those frames lie from it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Moves<'a> {
    /// The fields of the frame shown after and of the one shown before, where they have
    /// one.
    pub(crate) fields: [Option<&'a Field>; 2],
    /// How many pictures before the frame the one it predicts from is shown, and how many
    /// after it the other.
    pub(crate) spans: (u8, u8),
}

impl Moves<'_> {
    /// The vectors into the frame before and the frame after that the block at luma
    /// sample `at` starts from, if a field has one there.
    pub(crate) fn towards(&self, at: (usize, usize)) -> Option<[Mv; 2]> {
        let fields = self.fields.iter().flatten();
        fields.into_iter().find_map(|f| f.towards(at, self.spans))
    }
}

/// What a square is predicted from: its frames, its vector into each, and the sum of
/// absolute differences that leaves, to whole or half samples.
#[derive(Debug, Clone, Copy)]
struct Pick {
    refs: Refs,
    pair: [Mv; 2],
    sad: u64,
    cost: f64,
    bits: f64,
}

/// A guess at the bits of the vectors `pair` of a block predicted from `refs`, the
/// stack's first being `nearest`.
fn bits_of(refs: Refs, pair: [Mv; 2], nearest: [Mv; 2]) -> f64 {
    let [p0, p1] = pair;
    let [n0, n1] = nearest;
    let side = |mv: Mv, from: Mv| match mv == from {
        true => 1.0,
        false => 1.0 + mvcode::estimate_bits([mv[0] - from[0], mv[1] - from[1]]),
    };
    match refs {
        Refs::Last => side(p0, n0),
        Refs::Back => side(p1, n1),
        Refs::Both if pair == nearest => NEAREST_BITS,
        Refs::Both => side(p0, n0) + side(p1, n1),
    }
}

impl<T: Sample> Search<'_, '_, T> {
    /// The luma plane of the frame before, or of the one after.
    fn luma(&self, back: bool) -> &Plane<T> {
        let [last, ..] = &self.cell.reference.planes;
        match (&self.cell.back, back) {
            (Some(Back { reference, .. }), true) => {
                let [luma, ..] = &reference.planes;
                luma
            }
            _ => last,
        }
    }

    /// Searches the square `spot` in the frame before, or the one after if `back`,
    /// starting from `first` and `hints`, its vector's bits counted from `origin`.
    fn side(&self, back: bool, spot: &Spot, (first, origin): (Mv, Mv), hints: &Hints) -> Mv {
        let mut starts = Hints::of(&[first, origin]);
        hints.all().iter().for_each(|&mv| starts.push(mv));
        starts.push([0, 0]);
        let area = (spot.n * spot.n) as u64;
        let step = self.step();
        let enough = area * step / self.cell.bounds.enough.max(1);
        let work = (self.cell.tools.lambda.sqrt(), enough);
        let source = self.cell.source.from(0, spot.x, spot.y);
        let from = (starts.all(), origin);
        motion::search(self.luma(back), source, spot, from, work, APART_LIMIT).0
    }

    /// The sums of absolute differences of the block `spot` predicted from the frame
    /// before, from the frame after and from both, with the vectors `pair`, to whole or
    /// half samples.
    fn trio(&mut self, spot: &Spot, pair: [Mv; 2]) -> [u64; 3] {
        let (n, at) = (spot.n, (spot.x, spot.y, spot.n));
        let [p0, p1] = pair;
        let block = self.cell.source.from(0, spot.x, spot.y);
        let sides =
            [(false, p0), (true, p1)].map(|(back, mv)| lies(self.luma(back), (spot.x, spot.y), mv));
        if let Some(sads) = T::three(block, sides, n) {
            return sads;
        }
        let mut a = std::mem::take(&mut self.cell.work.near);
        let mut b = std::mem::take(&mut self.cell.work.tried.tried);
        let source = self.cell.source.from(0, spot.x, spot.y);
        let mut sads = [u64::MAX; 3];
        if let (Some(first), Some(second)) = (a.get_mut(..n * n), b.get_mut(..n * n)) {
            near(self.luma(false), at, p0, first);
            near(self.luma(true), at, p1, second);
            let one = T::sad(source, (first, n), None, n, u64::MAX);
            let other = T::sad(source, (second, n), None, n, u64::MAX);
            for (d, &s) in first.iter_mut().zip(&*second) {
                *d = T::of((Into::<u16>::into(*d) + Into::<u16>::into(s)).div_ceil(2));
            }
            sads = [one, other, T::sad(source, (first, n), None, n, u64::MAX)];
        }
        self.cell.work.near = a;
        self.cell.work.tried.tried = b;
        sads
    }

    /// Puts the block `spot` as `refs` predicts it with the vectors `pair`, to whole or
    /// half samples, into the work's near block.
    fn nearly(&mut self, spot: &Spot, refs: Refs, pair: [Mv; 2]) {
        let (n, at) = (spot.n, (spot.x, spot.y, spot.n));
        let [p0, p1] = pair;
        let mut out = std::mem::take(&mut self.cell.work.near);
        if let Some(block) = out.get_mut(..n * n) {
            match refs {
                Refs::Last => near(self.luma(false), at, p0, block),
                Refs::Back => near(self.luma(true), at, p1, block),
                Refs::Both => {
                    let mut other = std::mem::take(&mut self.cell.work.tried.tried);
                    near(self.luma(false), at, p0, block);
                    if let Some(second) = other.get_mut(..n * n) {
                        near(self.luma(true), at, p1, second);
                        for (d, &s) in block.iter_mut().zip(&*second) {
                            *d = T::of((Into::<u16>::into(*d) + Into::<u16>::into(s)).div_ceil(2));
                        }
                    }
                    self.cell.work.tried.tried = other;
                }
            }
        }
        self.cell.work.near = out;
    }

    /// Whether the square `spot`, whose prediction the work's near block holds with the
    /// sum of absolute differences `sad`, is split.
    fn splits_two(&self, spot: &Spot, sad: u64, step: u64) -> bool {
        let area = (spot.n * spot.n) as u64;
        let bounds = self.cell.bounds;
        if spot.n == 64 {
            return sad * bounds.whole_64 > area * step;
        }
        if sad * bounds.whole <= area * step {
            return false;
        }
        let (n, half) = (spot.n, spot.n / 2);
        let worst = [(0, 0), (half, 0), (0, half), (half, half)]
            .into_iter()
            .map(|(ox, oy)| {
                let source = self.cell.source.from(0, spot.x + ox, spot.y + oy);
                let pred = self.cell.work.near.get(oy * n + ox..).unwrap_or(&[]);
                T::sad(source, (pred, n), None, half, u64::MAX)
            })
            .max()
            .unwrap_or(0);
        spot.n == 32 || worst * 8 > sad * 3
    }

    /// The better of `best` and the square `spot` predicted with the vectors `pair`, from
    /// either frame or both.
    fn offer(
        &mut self,
        spot: &Spot,
        pair: [Mv; 2],
        nearest: [Mv; 2],
        best: Option<Pick>,
    ) -> Option<Pick> {
        let rate = self.cell.tools.lambda.sqrt();
        let sads = self.trio(spot, pair);
        let mut best = best;
        for (refs, sad) in [Refs::Last, Refs::Back, Refs::Both].into_iter().zip(sads) {
            if sad == u64::MAX {
                continue;
            }
            let bits = bits_of(refs, pair, nearest);
            let cost = sad as f64 + rate * bits;
            if best.is_none_or(|b| cost < b.cost) {
                best = Some(Pick {
                    refs,
                    pair,
                    sad,
                    cost,
                    bits,
                });
            }
        }
        best
    }

    /// The vectors the square `spot` at 4 × 4 block `at` may take without a search, the
    /// first being the stack's first for both frames, which skip mode takes; and how many.
    fn pairs(
        &self,
        spot: &Spot,
        at: (usize, usize, u32),
        hints: &[Hints; 2],
    ) -> ([[Mv; 2]; 5], usize) {
        let grid = &self.grid;
        let written = |r, c| grid.entry(r, c).written;
        let with = (Refs::Both, ALLOW_HIGH_PRECISION_MV);
        let stack = mvstack::find_for(grid, (written, |_, _| false), self.cell.tile, at, with);
        let nearest = [stack.mv(0), stack.second(0)];
        let (lo, hi) = bounds(spot, APART_LIMIT);
        let clamp = |mv: Mv| [mv[0].clamp(lo[0], hi[0]), mv[1].clamp(lo[1], hi[1])];
        let mut pairs = [nearest; 5];
        let mut count = 1;
        let dims = self.cell.dims;
        let centre = (
            (spot.x + spot.n / 2).min(dims.width - 1),
            (spot.y + spot.n / 2).min(dims.height - 1),
        );
        let [first, second] = hints;
        let ends =
            |pick: fn(&[Mv]) -> Option<&Mv>| Some([*pick(first.all())?, *pick(second.all())?]);
        let offered = [
            self.cell.moves.towards(centre),
            ends(<[Mv]>::first),
            ends(<[Mv]>::last),
            Some([[0, 0]; 2]),
        ];
        for pair in offered.into_iter().flatten() {
            let pair = pair.map(clamp);
            let known = pairs.iter().take(count).any(|p| *p == pair);
            if let (false, Some(slot)) = (known, pairs.get_mut(count)) {
                *slot = pair;
                count += 1;
            }
        }
        (pairs, count)
    }

    /// [`Search::node`] in a frame between two others, `hints` being the vectors to start
    /// from in each.
    pub(super) fn node_two(&mut self, r: usize, c: usize, bsl: u32, hints: &[Hints; 2]) -> Node {
        let dims = self.cell.dims;
        if r >= dims.mi_rows || c >= dims.mi_cols {
            return Node::Outside;
        }
        let half = 1usize << (bsl - 1);
        let whole = r + half < dims.mi_rows && c + half < dims.mi_cols;
        if bsl > 1 && !whole {
            return self.split_two(r, c, bsl, hints);
        }
        let n = 4usize << bsl;
        let (x, y) = (c * 4, r * 4);
        let area = (n * n) as u64;
        let step = self.step();
        let limits = self.cell.bounds;
        let spot = Spot {
            x,
            y,
            n,
            frame: (dims.width, dims.height),
        };
        let (pairs, count) = self.pairs(&spot, (r, c, bsl), hints);
        let [nearest, ..] = pairs;
        let mut best = None;
        for &pair in pairs.iter().take(count) {
            best = self.offer(&spot, pair, nearest, best);
        }
        // Where none of them fits, each frame is searched from the best.
        if let Some(pick) = best.filter(|pick| pick.sad * limits.early > area * step) {
            let [first, second] = hints;
            let [p0, p1] = pick.pair;
            let [n0, n1] = nearest;
            let a = self.side(false, &spot, (p0, n0), first);
            let b = self.side(true, &spot, (p1, n1), second);
            if !pairs.iter().take(count).any(|p| *p == [a, b]) {
                best = self.offer(&spot, [a, b], nearest, best);
            }
        }
        let Some(Pick {
            refs,
            pair,
            sad,
            bits,
            ..
        }) = best
        else {
            return Node::Outside;
        };
        let [p0, p1] = pair;
        if bsl > 1 && sad * limits.whole > area * step || bsl == 4 {
            if bsl < 4 {
                self.nearly(&spot, refs, pair);
            }
            if self.splits_two(&spot, sad, step) {
                let hints = [Hints::of(&[p0]), Hints::of(&[p1])];
                return self.split_two(r, c, bsl, &hints);
            }
        }
        let [n0, n1] = nearest;
        let (own, origin) = if refs == Refs::Back {
            (p1, n1)
        } else {
            (p0, n0)
        };
        // One frame's vector is refined as in a frame with one; two are left as they are.
        let (mv, luma) = if refs != Refs::Both && sad * LIVE_REFINE > area * step {
            let rate = self.cell.tools.lambda.sqrt();
            let source = self.cell.source.from(0, x, y);
            let cell = &mut *self.cell;
            let reference = match (&cell.back, refs) {
                (Some(back), Refs::Back) => &back.reference.planes,
                _ => &cell.reference.planes,
            };
            let [reference, ..] = reference;
            let room = (&mut cell.work.tried, &mut cell.work.passes);
            motion::refine(reference, source, &spot, (own, origin), rate, room)
        } else {
            (own, false)
        };
        let chosen = Candidate {
            inter: Inter {
                mode: inter_mode::ANY,
                ref_mv_idx: 0,
                mv,
            },
            bits,
        };
        let second = Second {
            refs,
            mv: if refs == Refs::Both { p1 } else { [0, 0] },
            skip_mode: false,
        };
        let choice = self.evaluate(&chosen, second, (x, y, bsl), luma);
        if bsl < 4 && !choice.skip && sad > area * step * limits.retry {
            let cost = choice.cost;
            self.retries.push(Retry { r, c, cost });
        }
        self.apply(r, c, bsl, &choice)
    }

    /// [`Search::split`] in a frame between two others.
    fn split_two(&mut self, r: usize, c: usize, bsl: u32, hints: &[Hints; 2]) -> Node {
        let half = 1usize << (bsl - 1);
        let mut hints = *hints;
        let places = [(r, c), (r, c + half), (r + half, c), (r + half, c + half)];
        let mut k = 0;
        let quarters = places.map(|(qr, qc)| {
            let coarse = [self.quarters.get(k), self.back_quarters.get(k)];
            k += 1;
            let mut own = [None; 2];
            for ((own, coarse), hints) in own.iter_mut().zip(coarse).zip(&mut hints) {
                *own = coarse
                    .copied()
                    .filter(|mv| bsl == 4 && !hints.all().contains(mv));
                own.iter().for_each(|&mv| hints.push(mv));
            }
            let node = self.node_two(qr, qc, bsl - 1, &hints);
            for (own, hints) in own.iter().zip(&mut hints) {
                own.iter().for_each(|&mv| hints.pop(mv));
            }
            for (found, hints) in vectors(&node).into_iter().zip(&mut hints) {
                if let Some(mv) = found.filter(|mv| !hints.all().contains(mv)) {
                    hints.push(mv);
                }
            }
            node
        });
        match self.joined(r, c, bsl, &quarters) {
            Some(whole) => whole,
            None => Node::Split(Box::new(quarters)),
        }
    }
}

/// The vectors into the frame before and the frame after of the first blocks of `node`
/// that have them.
fn vectors(node: &Node) -> [Option<Mv>; 2] {
    match node {
        Node::Block(b) => match (b.inter, b.second.refs) {
            (Some(inter), Refs::Last) => [Some(inter.mv), None],
            (Some(inter), Refs::Back) => [None, Some(inter.mv)],
            (Some(inter), Refs::Both) => [Some(inter.mv), Some(b.second.mv)],
            (None, _) => [None, None],
        },
        Node::Split(quarters) => {
            let mut out = [None; 2];
            for found in quarters.iter().map(vectors) {
                for (slot, found) in out.iter_mut().zip(found) {
                    *slot = slot.or(found);
                }
            }
            out
        }
        Node::Outside => [None, None],
    }
}
