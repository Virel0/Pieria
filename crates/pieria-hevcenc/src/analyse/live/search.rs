//! Vectors found quickly: whole samples step by step from the best of a few starts, then the place
//! between samples that the sums around the best one point to, and with time to spare a few around
//! that.

use super::Way;
use crate::analyse::motion::{apart, vector_bits};
use crate::analyse::{Block, Coding};
use crate::cu::{Cell, Motion, Mv, Pred};
use crate::inter::Reach;
use crate::mvpred::predictors;
use crate::params::Kind;
use crate::pixels::Lines;
use crate::plane::PAD;
use crate::sample::Sample;
use crate::simd;

/// How many steps of a sample a search takes at most in haste, and with time to spare.
const STEPS: usize = 6;
const STEPS_EASY: usize = 16;

/// Under which haste there is time to spare: for places a quarter of a sample from the best one,
/// and for ones half a sample from it before those.
const QUARTERS: u64 = 24;
const HALVES: u64 = 12;

/// The places a step goes to: left, right, up and down.
const SIDES: [[i32; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];

/// A vector found for one list.
#[derive(Debug, Clone, Copy)]
struct Found {
    mv: Mv,
    /// The predictor it is coded from, and its difference from that.
    index: u8,
    difference: Mv,
    bits: u32,
    left: [u32; 2],
    cost: u64,
}

impl Found {
    /// The prediction by it alone, from `list`.
    fn alone(self, list: usize) -> Way {
        let mut motion = Motion::NONE;
        let (mut mvd, mut mvp) = ([[0; 2]; 2], [0; 2]);
        for (l, (((mv, picture), mvd), mvp)) in (motion.mv.iter_mut())
            .zip(&mut motion.refs)
            .zip(&mut mvd)
            .zip(&mut mvp)
            .enumerate()
        {
            if l == list {
                (*mv, *picture, *mvd, *mvp) = (self.mv, 0, self.difference, self.index);
            }
        }
        let lists = 1 << list;
        Way {
            pred: Pred::Inter { lists, mvd, mvp },
            motion,
            left: self.left,
            cost: self.cost,
        }
    }
}

/// A vector of whole samples, and the sums of absolute differences before, at and after it,
/// across and down: `u32::MAX` where there is none.
struct Whole {
    mv: [i32; 2],
    sums: [[u32; 3]; 2],
}

/// How many quarters of a sample from the middle one of three places the least is, if the sums
/// there go down one side of it and up the other as steeply.
fn between([before, at, after]: [u32; 3]) -> i16 {
    if before == u32::MAX || after == u32::MAX {
        return 0;
    }
    let [before, at, after] = [before, at, after].map(i64::from);
    let deep = 2 * (before.max(after) - at);
    if deep <= 0 {
        return 0;
    }
    let lean = before - after;
    ((4 * lean + lean.signum() * deep / 2) / deep).clamp(-3, 3) as i16
}

impl<T: Sample> Coding<'_, T> {
    /// The best prediction of `block` by vectors of its own, from either list or both. The
    /// predictions stay in the scratch.
    pub(super) fn live_search(
        &mut self,
        block: &Block<'_>,
        candidates: &[Motion],
        reach: &Reach,
    ) -> Option<Way> {
        let (at, n) = (block.at, block.n());
        let lists = if self.pic.lists.kind == Kind::B { 2 } else { 1 };
        let mut found: [Option<Found>; 2] = [None; 2];
        for (list, found) in found.iter_mut().enumerate().take(lists) {
            *found = self.found((at, n), list, candidates, reach);
        }
        let ways = [0, 1].map(|list| found.get(list)?.map(|f| f.alone(list)));
        let best = ways.into_iter().flatten().min_by_key(|w| w.cost);
        let [Some(a), Some(b)] = found else {
            return best;
        };
        let left = self.left_by_both(at, n);
        let cost = self.lambda.search(left[0], a.bits + b.bits + 1);
        if best.is_some_and(|best| best.cost <= cost) {
            return best;
        }
        Some(Way {
            pred: Pred::Inter {
                lists: 3,
                mvd: [a.difference, b.difference],
                mvp: [a.index, b.index],
            },
            motion: Motion {
                mv: [a.mv, b.mv],
                refs: [0; 2],
            },
            left,
            cost,
        })
    }

    /// The vector into list `list` for the block of `n` samples at `at`, searched for from its
    /// predictors, the merge `candidates`' vectors and the look ahead's.
    fn found(
        &mut self,
        (at, n): ([usize; 2], usize),
        list: usize,
        candidates: &[Motion],
        reach: &Reach,
    ) -> Option<Found> {
        let two = {
            let row = &*self.row;
            let cell = |x: isize, y: isize| -> Cell { row.cell(x, y) };
            let past = |list: usize| self.past(list, at, n);
            predictors(&self.pic.lists, &cell, &past, at, n, list)
        };
        let [first, second] = two;
        let mut starts: [Mv; 8] = [first; 8];
        let used = candidates.iter().filter(|m| m.uses(list));
        let used = used.filter_map(|m| m.mv.get(list)).copied();
        let more = used.chain(self.ahead(at, n, list)).chain([second]);
        for (to, from) in starts.iter_mut().skip(1).zip(more) {
            *to = from;
        }
        let (mv, left) = self.quick((at, n), list, &starts, reach)?;
        let bits = two.map(|p| vector_bits(apart(mv, p)));
        let (index, predictor, bits) = if bits[1] < bits[0] {
            (1, second, bits[1])
        } else {
            (0, first, bits[0])
        };
        Some(Found {
            mv,
            index,
            difference: apart(mv, predictor).map(|v| v.clamp(-32768, 32767) as i16),
            bits: bits + 1,
            left,
            cost: self.lambda.search(left[0], bits + 1),
        })
    }

    /// The vector into list `list` searched for from `starts`, the first of them its predictor,
    /// and what it leaves with its worst 8x8. Its prediction stays in the list's scratch.
    fn quick(
        &mut self,
        (at, n): ([usize; 2], usize),
        list: usize,
        starts: &[Mv; 8],
        reach: &Reach,
    ) -> Option<(Mv, [u32; 2])> {
        let whole = self.quick_whole((at, n), list, starts, reach)?;
        let mv: Mv = whole.mv.map(|v| (4 * v) as i16);
        let left = self.left_and_worst(at, n, list, mv);
        let part = whole.sums.map(between);
        let lambda = self.lambda.faded(self.pic.header.fade());
        let price =
            |mv: Mv, left: [u32; 2]| lambda.search(left[0], vector_bits(apart(mv, starts[0])));
        let mut best = (mv, left, price(mv, left));
        // Goes to the place `by` from `from` if that is better, and says so.
        let mut to = |this: &mut Self, from: Mv, by: Mv| {
            let mv = [from[0] + by[0], from[1] + by[1]];
            if by == [0; 2] || !reach.holds(mv) {
                return false;
            }
            this.set_aside(list);
            let left = this.left_and_worst(at, n, list, mv);
            let better = price(mv, left) < best.2;
            if better {
                best = (mv, left, price(mv, left));
            } else {
                this.set_aside(list);
            }
            better
        };
        let mut middle = mv;
        if to(self, mv, part) {
            middle = [mv[0] + part[0], mv[1] + part[1]];
        }
        let haste = self.pic.shape.haste;
        for (step, most) in [(2i16, HALVES), (1, QUARTERS)] {
            if haste >= most {
                continue;
            }
            let from = middle;
            for axis in [[step, 0], [0, step]] {
                for by in [axis, axis.map(|v| -v)] {
                    if to(self, from, by) {
                        middle = [from[0] + by[0], from[1] + by[1]];
                        break;
                    }
                }
            }
        }
        let (mv, left, _) = best;
        Some((mv, left))
    }

    /// Swaps list `list`'s prediction with the spare one.
    fn set_aside(&mut self, list: usize) {
        let s = &mut self.row.scratch;
        if let Some(fine) = s.fine.get_mut(list) {
            std::mem::swap(fine, &mut s.spare);
        }
    }

    /// The best vector of whole samples from `starts` or none at all, by absolute differences.
    fn quick_whole(
        &self,
        (at, n): ([usize; 2], usize),
        list: usize,
        starts: &[Mv; 8],
        reach: &Reach,
    ) -> Option<Whole> {
        let reference = self.refs.get(list).copied().flatten()?;
        let source = self.pic.sought()?;
        let least = reach.least.map(|v| (i32::from(v) + 3) >> 2);
        let most = reach.most.map(|v| i32::from(v) >> 2);
        let level = simd::level();
        let sad = |[mx, my]: [i32; 2]| -> u32 {
            if mx < least[0] || mx > most[0] || my < least[1] || my > most[1] {
                return u32::MAX;
            }
            let first = (PAD as i32 + at[0] as i32 + mx).max(0) as usize;
            let (mut sum, mut y) = (0, 0);
            while y < n {
                let from = at[1] as isize + my as isize + y as isize;
                let (lines, stride, count) = reference.run(0, from, n - y);
                let lines = Lines::from(lines, stride, [first, 0]);
                let source = source.block([at[0], at[1] + y]);
                sum += T::sad(level, source, lines, [n, count], u64::MAX);
                y += count;
            }
            sum
        };
        let lambda = self.lambda.faded(self.pic.header.fade());
        let predictor = starts[0].map(i32::from);
        let cost = |mv: [i32; 2], sum: u32| match sum {
            u32::MAX => u64::MAX,
            _ => lambda.search(
                sum,
                vector_bits([4 * mv[0] - predictor[0], 4 * mv[1] - predictor[1]]),
            ),
        };
        // The best place, its sum and its cost.
        let mut best = ([0; 2], u32::MAX, u64::MAX);
        let mut seen = [[i32::MAX; 2]; 9];
        for (k, start) in starts.iter().chain([&[0; 2]]).enumerate() {
            let mv = reach.clamp(*start).map(|v| (i32::from(v) + 2) >> 2);
            if seen.contains(&mv) {
                continue;
            }
            if let Some(slot) = seen.get_mut(k) {
                *slot = mv;
            }
            let sum = sad(mv);
            if cost(mv, sum) < best.2 {
                best = (mv, sum, cost(mv, sum));
            }
        }
        if best.2 == u64::MAX {
            return None;
        }
        let mut sums = [u32::MAX; 4];
        // The side the last step came from, and the sum there.
        let mut known: Option<(usize, u32)> = None;
        let steps = if self.pic.shape.haste < QUARTERS {
            STEPS_EASY
        } else {
            STEPS
        };
        for _ in 0..steps {
            let ([x, y], ..) = best;
            let (mut next, mut way) = (best, 0);
            for (k, (sum, [dx, dy])) in sums.iter_mut().zip(SIDES).enumerate() {
                let to = [x + dx, y + dy];
                *sum = match known {
                    Some((from, sum)) if from == k => sum,
                    _ => sad(to),
                };
                if cost(to, *sum) < next.2 {
                    (next, way) = ((to, *sum, cost(to, *sum)), k);
                }
            }
            if next.2 == best.2 {
                let [left, right, up, down] = sums;
                let sums = [[left, best.1, right], [up, best.1, down]];
                return Some(Whole { mv: best.0, sums });
            }
            known = Some((way ^ 1, best.1));
            best = next;
        }
        let sums = [[u32::MAX; 3]; 2];
        Some(Whole { mv: best.0, sums })
    }
}
