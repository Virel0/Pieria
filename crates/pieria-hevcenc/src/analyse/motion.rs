//! Searching a reference picture for a block: whole samples by a hexagon that moves while it
//! finds better (Zhu, Lin and Chau 2002), then half and quarter samples around the best.

use super::Coding;
use crate::cu::Mv;
use crate::inter::{From, Reach, one};
use crate::pixels::{residual, sad, satd};
use crate::plane::PAD;
use crate::sample::Sample;

/// How often the hexagon may move.
const MOVES: usize = 24;

/// Roughly the bits of a vector's difference `d` from its predictor (7.3.8.9).
pub(super) fn vector_bits(d: [i32; 2]) -> u32 {
    d.map(|c| match c.unsigned_abs() {
        0 => 1,
        a => 2 * a.ilog2() + 3,
    })
    .iter()
    .sum()
}

/// `a` less `b`, as wide numbers.
pub(super) fn apart(a: Mv, b: Mv) -> [i32; 2] {
    [
        i32::from(a[0]) - i32::from(b[0]),
        i32::from(a[1]) - i32::from(b[1]),
    ]
}

impl<T: Sample> Coding<'_, T> {
    /// What the luma prediction of the block of `n` samples at `at` by `mv` into list `list`
    /// leaves, after a Hadamard transform.
    pub(super) fn left_by(&mut self, at: [usize; 2], n: usize, list: usize, mv: Mv) -> u32 {
        let depth = self.pic.shape.depth;
        let (Some(reference), Some(source)) = (
            self.refs.get(list).copied().flatten(),
            self.pic.source.planes.first(),
        ) else {
            return u32::MAX;
        };
        let from = From {
            reference,
            plane: 0,
            depth,
        };
        let s = &mut self.row.scratch;
        let Some(fine) = s.fine.first_mut() else {
            return u32::MAX;
        };
        from.predict(at, mv, [n, n], &mut s.lines, fine);
        one(fine, depth, &mut s.block);
        residual(
            source.lines_from(at[0], at[1]),
            &s.block,
            n,
            &mut s.work.residual,
        );
        satd(&s.work.residual, n)
    }

    /// The vector into list `list` for the block of `n` samples at `at` that costs the least
    /// with predictor `predictor`, searched from `starts`, and its cost.
    pub(super) fn search(
        &mut self,
        (at, n): ([usize; 2], usize),
        list: usize,
        predictor: Mv,
        starts: &[Mv],
        reach: &Reach,
    ) -> (Mv, u64) {
        let (Some(reference), Some(source)) = (
            self.refs.get(list).copied().flatten(),
            self.pic.source.planes.first(),
        ) else {
            return ([0; 2], u64::MAX);
        };
        let lambda = self.pic.lambda;
        // Whole samples within reach.
        let least = reach.least.map(|v| (i32::from(v) + 3) >> 2);
        let most = reach.most.map(|v| i32::from(v) >> 2);
        let whole = |[mx, my]: [i32; 2]| -> u64 {
            if mx < least[0] || mx > most[0] || my < least[1] || my > most[1] {
                return u64::MAX;
            }
            let first = (PAD as i32 + at[0] as i32 + mx).max(0) as usize;
            let lines = (0..n).map(|j| {
                let line = reference.line(0, at[1] as isize + my as isize + j as isize);
                line.get(first..).unwrap_or_default()
            });
            let sum = sad(source.lines_from(at[0], at[1]).take(n), lines, n);
            let d = [
                4 * mx - i32::from(predictor[0]),
                4 * my - i32::from(predictor[1]),
            ];
            lambda.search(sum, vector_bits(d))
        };
        let mut best = ([0i32; 2], u64::MAX);
        for start in starts.iter().chain([&[0; 2]]) {
            let mv = reach.clamp(*start).map(|v| (i32::from(v) + 2) >> 2);
            let cost = whole(mv);
            if cost < best.1 {
                best = (mv, cost);
            }
        }
        for _ in 0..MOVES {
            let ([x, y], before) = best;
            for [dx, dy] in [[2, 0], [-2, 0], [1, 2], [-1, 2], [1, -2], [-1, -2]] {
                let cost = whole([x + dx, y + dy]);
                if cost < best.1 {
                    best = ([x + dx, y + dy], cost);
                }
            }
            if best.1 == before {
                break;
            }
        }
        let [x, y] = best.0;
        for [dx, dy] in [
            [1, 0],
            [-1, 0],
            [0, 1],
            [0, -1],
            [1, 1],
            [-1, 1],
            [1, -1],
            [-1, -1],
        ] {
            let cost = whole([x + dx, y + dy]);
            if cost < best.1 {
                best = ([x + dx, y + dy], cost);
            }
        }
        if best.1 == u64::MAX {
            return ([0; 2], u64::MAX);
        }
        let mut mv: Mv = best.0.map(|v| (4 * v) as i16);
        let mut cost = lambda.search(
            self.left_by(at, n, list, mv),
            vector_bits(apart(mv, predictor)),
        );
        for step in [2i16, 1] {
            let [x, y] = mv;
            for [dx, dy] in [
                [1, 0],
                [-1, 0],
                [0, 1],
                [0, -1],
                [1, 1],
                [-1, 1],
                [1, -1],
                [-1, -1],
            ] {
                let to = [x + dx * step, y + dy * step];
                if !reach.holds(to) {
                    continue;
                }
                let left = self.left_by(at, n, list, to);
                let now = lambda.search(left, vector_bits(apart(to, predictor)));
                if now < cost {
                    (mv, cost) = (to, now);
                }
            }
        }
        (mv, cost)
    }
}
