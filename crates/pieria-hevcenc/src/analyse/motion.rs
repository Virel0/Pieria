//! Searching a reference picture for a block: whole samples by a hexagon that moves while it
//! finds better (Zhu, Lin and Chau 2002), then half and quarter samples around the best.

use super::Coding;
use crate::cu::Mv;
use crate::inter::{From, Reach, one};
use crate::pixels::{Lines, left};
use crate::plane::PAD;
use crate::sample::Sample;
use crate::simd;

/// How often the hexagon may move.
const MOVES: usize = 24;

/// The places of the hexagon around the best.
const HEXAGON: [[i32; 2]; 6] = [[2, 0], [-2, 0], [1, 2], [-1, 2], [1, -2], [-1, -2]];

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
    /// Whether a list's predictions are kept in its own scratch as they are searched, and what is
    /// searched is made of the block's samples alone. Streams with one quantiser are as
    /// `tests/files/decoded.txt` has them: their search takes two of a place's eight quarter
    /// samples from what the scratch last held where no half sample did better.
    pub(super) fn keeps(&self) -> bool {
        self.pic.shape.deltas
    }

    /// Whose scratch predictions from `list` are searched in.
    fn own(&self, list: usize) -> usize {
        if self.keeps() { list } else { 0 }
    }

    /// What the luma prediction of the block of `n` samples at `at` by `mv` into list `list`
    /// leaves, after a Hadamard transform. The prediction stays in the scratch of [`Self::own`].
    pub(super) fn left_by(&mut self, at: [usize; 2], n: usize, list: usize, mv: Mv) -> u32 {
        let depth = self.pic.shape.depth;
        let (Some(reference), Some(source)) =
            (self.refs.get(list).copied().flatten(), self.pic.sought())
        else {
            return u32::MAX;
        };
        let from = From {
            reference,
            plane: 0,
            depth,
        };
        let own = self.own(list);
        let s = &mut self.row.scratch;
        let Some(fine) = s.fine.get_mut(own) else {
            return u32::MAX;
        };
        from.predict(at, mv, [n, n], &mut s.lines, fine);
        one(fine, depth, s.block.get_mut(..n * n).unwrap_or_default());
        let block = Lines::from(&s.block, n, [0; 2]);
        left(source.block(at), [block; 2], n)[0]
    }

    /// A vector into list `list` for the block of `n` samples at `at`. Units of 32 and 64 are
    /// searched for themselves. Each block of 16 of a coding tree block is searched once, when
    /// a unit of 16 or of 8 in it first asks, and both take that vector: searching every unit
    /// of 8 took an eighth more instructions for 1.4 % fewer bits, which a thorough stream does.
    pub(super) fn vector_for(
        &mut self,
        (at, n): ([usize; 2], usize),
        list: usize,
        predictor: Mv,
        starts: &[Mv],
        reach: &Reach,
    ) -> Mv {
        let [wide, high] = self.pic.shape.coded;
        let block = at.map(|v| v & !15);
        let own = n > 16 || (n == 8 && self.pic.shape.thorough);
        if own || block[0] + 16 > wide || block[1] + 16 > high {
            return self.search((at, n), list, predictor, starts, reach).0;
        }
        let within = (1usize << self.pic.shape.ctu_log2) - 1;
        let place = (block[1] & within) / 16 * 4 + (block[0] & within) / 16;
        let known = self.row.scratch.field.get(list).and_then(|f| f.get(place));
        if let Some(mv) = known.copied().flatten() {
            return reach.clamp(mv);
        }
        let whole = Reach::new(block, 16, wide, self.ready);
        let (mv, _) = self.search((block, 16), list, predictor, starts, &whole);
        let field = self.row.scratch.field.get_mut(list);
        if let Some(slot) = field.and_then(|f| f.get_mut(place)) {
            *slot = Some(mv);
        }
        reach.clamp(mv)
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
        let (Some(reference), Some(source)) =
            (self.refs.get(list).copied().flatten(), self.pic.sought())
        else {
            return ([0; 2], u64::MAX);
        };
        let lambda = self.lambda.faded(self.pic.header.weights);
        // Whole samples within reach.
        let least = reach.least.map(|v| (i32::from(v) + 3) >> 2);
        let most = reach.most.map(|v| i32::from(v) >> 2);
        let level = simd::level();
        // The cost of a vector, or any past `best` if it is past it.
        let whole = |[mx, my]: [i32; 2], best: u64| -> u64 {
            if mx < least[0] || mx > most[0] || my < least[1] || my > most[1] {
                return u64::MAX;
            }
            let d = [
                4 * mx - i32::from(predictor[0]),
                4 * my - i32::from(predictor[1]),
            ];
            let bits = vector_bits(d);
            let most = best.saturating_sub(lambda.search(0, bits)) >> 8;
            let first = (PAD as i32 + at[0] as i32 + mx).max(0) as usize;
            let (mut sum, mut y) = (0, 0);
            while y < n && u64::from(sum) <= most {
                let from = at[1] as isize + my as isize + y as isize;
                let (lines, stride, count) = reference.run(0, from, n - y);
                let lines = Lines::from(lines, stride, [first, 0]);
                let source = source.block([at[0], at[1] + y]);
                sum += T::sad(level, source, lines, [n, count], most - u64::from(sum));
                y += count;
            }
            lambda.search(sum, bits)
        };
        let mut best = ([0i32; 2], u64::MAX);
        for start in starts.iter().chain([&[0; 2]]) {
            let mv = reach.clamp(*start).map(|v| (i32::from(v) + 2) >> 2);
            let cost = whole(mv, best.1);
            if cost < best.1 {
                best = (mv, cost);
            }
        }
        // How the hexagon last moved: half its places were tried around the one before.
        let mut moved = [0; 2];
        for _ in 0..MOVES {
            let ([x, y], before) = best;
            for [dx, dy] in HEXAGON {
                let from_last = [dx + moved[0], dy + moved[1]];
                if moved != [0; 2] && (from_last == [0; 2] || HEXAGON.contains(&from_last)) {
                    continue;
                }
                let cost = whole([x + dx, y + dy], best.1);
                if cost < best.1 {
                    best = ([x + dx, y + dy], cost);
                }
            }
            if best.1 == before {
                break;
            }
            moved = [best.0[0] - x, best.0[1] - y];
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
            let cost = whole([x + dx, y + dy], best.1);
            if cost < best.1 {
                best = ([x + dx, y + dy], cost);
            }
        }
        if best.1 == u64::MAX {
            return ([0; 2], u64::MAX);
        }
        self.fraction((at, n), list, predictor, reach, best.0)
    }

    /// The vector within a sample of the block's place `whole` samples away that costs the
    /// least, and its cost.
    fn fraction(
        &mut self,
        (at, n): ([usize; 2], usize),
        list: usize,
        predictor: Mv,
        reach: &Reach,
        best: [i32; 2],
    ) -> (Mv, u64) {
        let lambda = self.lambda.faded(self.pic.header.weights);
        // Half samples by the stream's own filters around the best place, then quarter
        // samples as the means of their neighbours, which is near what the filters give. The
        // plane half a sample both ways costs the most, and is made only if a half sample
        // across or down does better than the whole one: the two between it and the middle's
        // other neighbours are tried then, and the quarter samples around the best.
        self.around(at, n, list, best, 0..3);
        let whole: Mv = best.map(|v| (4 * v) as i16);
        let mut found = ([0i16; 2], u64::MAX);
        let try_at = |this: &Self, part: Mv, found: &mut (Mv, u64)| {
            let to = [whole[0] + part[0], whole[1] + part[1]];
            if reach.holds(to) {
                let left = this.left_around(at, n, part);
                let now = lambda.search(left, vector_bits(apart(to, predictor)));
                if now < found.1 {
                    *found = (part, now);
                }
            }
        };
        for part in [[0, 0], [2, 0], [-2, 0], [0, 2], [0, -2]] {
            try_at(self, part, &mut found);
        }
        let [x, y] = found.0;
        if [x, y] != [0, 0] {
            self.around(at, n, list, best, 3..4);
            let corners = if x != 0 {
                [[x, 2], [x, -2]]
            } else {
                [[2, y], [-2, y]]
            };
            for part in corners {
                try_at(self, part, &mut found);
            }
        }
        let [x, y] = found.0;
        for [dx, dy] in NEAR.into_iter().skip(1) {
            try_at(self, [x + dx, y + dy], &mut found);
        }
        if found.1 == u64::MAX {
            return ([0; 2], u64::MAX);
        }
        let mv = [whole[0] + found.0[0], whole[1] + found.0[1]];
        (mv, found.1)
    }

    /// Fills those of the scratch planes that `planes` names with the reference picture's
    /// samples around the block of `n` samples at `at` moved by `whole` samples, at whole and
    /// half samples.
    fn around(
        &mut self,
        at: [usize; 2],
        n: usize,
        list: usize,
        whole: [i32; 2],
        planes: std::ops::Range<usize>,
    ) {
        let depth = self.pic.shape.depth;
        let Some(reference) = self.refs.get(list).copied().flatten() else {
            return;
        };
        let from = From {
            reference,
            plane: 0,
            depth,
        };
        let (own, keeps) = (self.own(list), self.keeps());
        let s = &mut self.row.scratch;
        let Some(fine) = s.fine.get_mut(own) else {
            return;
        };
        for (phase, plane) in s.around.iter_mut().enumerate() {
            if !planes.contains(&phase) {
                continue;
            }
            if phase == 0 {
                // The reference's own samples.
                let first = (PAD as i32 + at[0] as i32 + whole[0] - 1).max(0) as usize;
                let top = at[1] as isize + whole[1] as isize - 1;
                for (y, to) in plane.chunks_exact_mut(n + 2).take(n + 2).enumerate() {
                    let line = reference.line(0, top + y as isize);
                    for (t, &v) in to.iter_mut().zip(line.get(first..).unwrap_or_default()) {
                        *t = Into::<u32>::into(v) as u16;
                    }
                }
                continue;
            }
            let part = [phase as i32 & 1, phase as i32 >> 1];
            let mv = [
                (4 * (whole[0] - 1) + 2 * part[0]) as i16,
                (4 * (whole[1] - 1) + 2 * part[1]) as i16,
            ];
            from.predict(at, mv, [n + 2, n + 2], &mut s.lines, fine);
            let count = if keeps {
                (n + 2) * (n + 2)
            } else {
                plane.len()
            };
            one(fine, depth, plane.get_mut(..count).unwrap_or_default());
        }
    }

    /// What the luma prediction of the block of `n` samples at `at` leaves, by the scratch
    /// planes at `part` quarter samples from their middle, each within 3, after a Hadamard
    /// transform.
    fn left_around(&self, at: [usize; 2], n: usize, part: Mv) -> u32 {
        let Some(source) = self.pic.sought() else {
            return u32::MAX;
        };
        let around = &self.row.scratch.around;
        // The block at an even place, in quarter samples from the planes' first sample.
        let lines = |[x, y]: [i16; 2]| {
            let phase = usize::from(x & 2 != 0) | usize::from(y & 2 != 0) << 1;
            let plane = around.get(phase).map_or(&[][..], |p| &p[..]);
            Lines::from(plane, n + 2, [(x >> 2) as usize, (y >> 2) as usize])
        };
        let [x, y] = [part[0] + 4, part[1] + 4];
        let (odd_x, odd_y) = (x & 1 != 0, y & 1 != 0);
        // An odd place is between two even ones: side by side, above each other, or across, and
        // then those half a sample to the right and half a sample down, which are always made.
        let half = |v: i16| if v & 3 == 1 { v + 1 } else { v - 1 };
        let whole = |v: i16| 2 * v - half(v);
        let (a, b) = match (odd_x, odd_y) {
            (false, false) => ([x, y], [x, y]),
            (true, false) => ([x - 1, y], [x + 1, y]),
            (false, true) => ([x, y - 1], [x, y + 1]),
            (true, true) if self.keeps() => ([half(x), whole(y)], [whole(x), half(y)]),
            (true, true) => ([x + 1, y - 1], [x - 1, y + 1]),
        };
        left(source.block(at), [lines(a), lines(b)], n)[0]
    }
}

/// A place and the eight around it.
const NEAR: [[i16; 2]; 9] = [
    [0, 0],
    [1, 0],
    [-1, 0],
    [0, 1],
    [0, -1],
    [1, 1],
    [-1, 1],
    [1, -1],
    [-1, -1],
];
