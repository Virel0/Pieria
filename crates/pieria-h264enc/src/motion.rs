//! Motion search: whole samples by hexagons (Zhu, Lin and Chau, "Hexagon-based search pattern
//! for fast block motion estimation", IEEE Transactions on Circuits and Systems for Video
//! Technology, 2002) from the best of the neighbours' vectors, then halves and quarters.

use std::cell::OnceCell;

use crate::cost::Lambda;
use crate::interp::{self, Halves};
use crate::mb::Vector;
use crate::pixels::satd;
use crate::plane::{PAD, Window};

/// Whole lines a macroblock's vector may reach up and down. Down decides how many rows of the
/// reference picture a row waits for, so both are the format's, whatever the threads.
pub(crate) const UP: i16 = 44;
pub(crate) const DOWN: i16 = 40;

/// Whole samples a predicted macroblock may lie past the picture's sides: as far as [`Halves`]
/// finds the samples it takes held, also around a macroblock's right half.
const PAST: usize = 20;
const _: () = assert!(PAST + 8 + interp::AFTER <= 16 + PAD);

/// The most steps of the large hexagon.
const STEPS: usize = 8;

/// The large hexagon's corners, in turn around it.
const HEXAGON: [Vector; 6] = [[-2, 0], [-1, -2], [1, -2], [2, 0], [1, 2], [-1, 2]];

/// The search of one macroblock.
#[derive(Clone, Copy)]
pub(crate) struct Search<'a> {
    pub(crate) window: &'a Window<'a>,
    /// The macroblock's first sample in the picture.
    pub(crate) x: usize,
    pub(crate) y: usize,
    /// The whole samples a vector may go to, across and down: least and most.
    pub(crate) across: [i16; 2],
    pub(crate) lambda: Lambda,
    /// Whether it leaves out the places least likely to be the best, as a picture that few or none
    /// are predicted from may have.
    pub(crate) brief: bool,
}

/// What a search found for a block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found<const W: usize, const H: usize> {
    pub(crate) mv: Vector,
    /// The transformed differences' sum.
    pub(crate) apart: u32,
    /// The same and the vector's bits.
    pub(crate) cost: u32,
    pub(crate) prediction: [[u8; W]; H],
}

/// The samples at half places around a macroblock moved by a whole vector, kept for its parts.
pub(crate) type Kept<'a> = OnceCell<(Vector, Halves<'a>)>;

/// The nearest whole vector.
fn whole(mv: Vector) -> Vector {
    mv.map(|v| (v + 2) >> 2)
}

impl<'a> Search<'a> {
    /// The search of the macroblock at (`x`, `y`) of a picture `width` samples wide.
    pub(crate) fn new(
        window: &'a Window<'a>,
        (x, y): (usize, usize),
        width: usize,
        lambda: Lambda,
    ) -> Self {
        // A level's largest width is 16880 samples, within an i16; vectors go −2048 to 2047.75
        // samples across (table A-1's note), which 2000 whole samples keep to.
        let side = |room: usize| (room + PAST).min(2_000) as i16;
        Self {
            window,
            x,
            y,
            across: [-side(x), side(width - 16 - x)],
            lambda,
            brief: false,
        }
    }

    /// Whether the samples a vector points at are held, and allowed.
    pub(crate) fn reaches(&self, [x, y]: Vector) -> bool {
        let [least, most] = self.across;
        (4 * least..=4 * most).contains(&x) && (-4 * UP..=4 * DOWN).contains(&y)
    }

    fn holds(&self, [x, y]: Vector) -> bool {
        let [least, most] = self.across;
        (least..=most).contains(&x) && (-UP..=DOWN).contains(&y)
    }

    /// The macroblock's part at (`ox`, `oy`) predicted by `mv`.
    pub(crate) fn predict<const W: usize, const H: usize>(
        &self,
        (ox, oy): (usize, usize),
        mv: Vector,
    ) -> [[u8; W]; H] {
        let [dx, dy] = mv.map(|v| isize::from(v >> 2));
        let (x, y) = ((self.x + ox) as isize + dx, (self.y + oy) as isize + dy);
        interp::luma(self.window, (x, y), mv.map(|v| v & 3))
    }

    /// The best whole vector, in whole samples, for `block`, the macroblock's part at (`ox`, `oy`),
    /// and its cost by plain differences. Its vector is coded as its difference from `from`, and the
    /// search starts from `starts` too.
    pub(crate) fn nearest<const W: usize, const H: usize>(
        &self,
        block: &[[u8; W]; H],
        (ox, oy): (usize, usize),
        from: Vector,
        starts: &[Vector],
    ) -> (Vector, u32) {
        let (x, y) = ((self.x + ox) as isize, (self.y + oy) as isize);
        let mut best = ([0; 2], u32::MAX);
        let try_at = |best: &mut (Vector, u32), mv: Vector| {
            let bits = self.lambda.vector(mv.map(|v| 4 * v), from);
            if !self.holds(mv) || bits >= best.1 {
                return;
            }
            let [dx, dy] = mv.map(isize::from);
            let sum = self.window.sad(block, (x + dx, y + dy), best.1 - bits);
            if sum < best.1 - bits {
                *best = (mv, sum + bits);
            }
        };
        try_at(&mut best, [0; 2]);
        let mut tried = [0; 2];
        for &start in std::iter::once(&from).chain(starts) {
            let [least, most] = self.across;
            let [sx, sy] = whole(start);
            let start = [sx.clamp(least, most), sy.clamp(-UP, DOWN)];
            if start != [0; 2] && start != tried {
                try_at(&mut best, start);
                tried = start;
            }
        }
        // Of the hexagon around a corner of the last, only that corner's side is new.
        let mut side = None;
        for _ in 0..STEPS {
            let ([cx, cy], mut moved) = (best.0, None);
            for (i, [dx, dy]) in HEXAGON.into_iter().enumerate() {
                if side.is_none_or(|side: usize| (i + 7 - side) % 6 < 3) {
                    let before = best.0;
                    try_at(&mut best, [cx + dx, cy + dy]);
                    if best.0 != before {
                        moved = Some(i);
                    }
                }
            }
            if moved.is_none() {
                break;
            }
            side = moved;
        }
        let [cx, cy] = best.0;
        for [dx, dy] in [[0, -1], [-1, 0], [1, 0], [0, 1]] {
            try_at(&mut best, [cx + dx, cy + dy]);
        }
        let [x, y] = best.0;
        if !self.brief {
            for [dx, dy] in [[-1, -1], [1, -1], [-1, 1], [1, 1]] {
                try_at(&mut best, [cx + dx, cy + dy]);
            }
        } else if [x, y] != [cx, cy] {
            // Of the diagonal neighbours, those next to a better one of the others are the
            // likely ones.
            let (dx, dy) = (y - cy, x - cx);
            try_at(&mut best, [x + dx, y + dy]);
            try_at(&mut best, [x - dx, y - dy]);
        }
        best
    }

    /// The best vector around the whole one `whole` for the macroblock's part at (`ox`, `oy`): the
    /// halves next to it, then the quarters next to the best. What the whole macroblock's search
    /// finds around `whole` is `kept` for those of its parts after it.
    pub(crate) fn refine<const W: usize, const H: usize>(
        &self,
        block: &[[u8; W]; H],
        (ox, oy): (usize, usize),
        (from, whole): (Vector, Vector),
        kept: &Kept<'a>,
    ) -> Found<W, H> {
        let [ax, ay] = whole;
        let around = |(ox, oy): (usize, usize)| {
            let (x, y) = ((self.x + ox) as isize, (self.y + oy) as isize);
            let start = (x + isize::from(ax), y + isize::from(ay));
            Halves::new(self.window, start, (W, H))
        };
        let kept = match (W, H) {
            (16, 16) => Some(kept.get_or_init(|| (whole, around((0, 0))))),
            _ => kept.get(),
        };
        let own;
        let (halves, at) = match kept {
            Some((of, halves)) if *of == whole => (halves, (ox, oy)),
            _ => {
                own = around((ox, oy));
                (&own, (0, 0))
            }
        };
        // Two blocks by turns: a prediction is made in the one that doesn't hold the best so far.
        let mut blocks = [[[0; W]; H]; 2];
        let [first, second] = &mut blocks;
        let (mut held, mut spare) = (first, second);
        let measure = |[dx, dy]: Vector, prediction: &mut [[u8; W]; H]| {
            halves.put(at, [dx, dy], prediction);
            let mv = [4 * ax + dx, 4 * ay + dy];
            let apart = satd(block, prediction);
            (mv, apart, apart + self.lambda.vector(mv, from))
        };
        let (mut centre, mut best) = ([0; 2], measure([0; 2], held));
        for by in [2, 1] {
            let [cx, cy] = centre;
            for [dx, dy] in [[0, by], [by, 0]] {
                // Where one side is better the other hardly ever is.
                for side in [-1, 1] {
                    let d = [cx + side * dx, cy + side * dy];
                    let found = measure(d, spare);
                    // The limits are the whole vector's, so a fraction past them is left out.
                    if found.2 < best.2 && self.reaches(found.0) {
                        (centre, best) = (d, found);
                        std::mem::swap(&mut held, &mut spare);
                        break;
                    }
                }
            }
            // Where no half is better, a quarter gains too little to look for it.
            if centre == [0; 2] {
                break;
            }
        }
        let (mv, apart, cost) = best;
        Found {
            mv,
            apart,
            cost,
            prediction: *held,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane::strip_of;

    /// A whole search.
    fn run<'a, const W: usize, const H: usize>(
        s: &Search<'a>,
        block: &[[u8; W]; H],
        at: (usize, usize),
        (from, starts): (Vector, &[Vector]),
        kept: &Kept<'a>,
    ) -> Found<W, H> {
        let whole = s.nearest(block, at, from, starts).0;
        s.refine(block, at, (from, whole), kept)
    }

    #[test]
    fn a_shift_is_found_and_stays_in_reach() {
        let wave = |x: f64, y: f64| {
            (128.0 + 60.0 * (x / 9.0 + y / 23.0).sin() + 50.0 * (y / 7.0 - x / 31.0).cos()) as u8
        };
        // A smooth picture 96 samples wide of three rows.
        let strips = [0, 1, 2].map(|row| strip_of(6, row, |_, x, y| wave(x as f64, y as f64)));
        let w = Window::new((-32, 76), 3, |row| strips.get(row));
        for (dx, dy) in [(0.0, 0.0), (5.0, -3.0), (-7.5, 4.0), (2.25, 1.75)] {
            let block: [[u8; 16]; 16] = std::array::from_fn(|y| {
                std::array::from_fn(|x| wave(32.0 + x as f64 + dx, 16.0 + y as f64 + dy))
            });
            let s = Search::new(&w, (32, 16), 96, Lambda::new(10));
            let found = run(&s, &block, (0, 0), ([0; 2], &[]), &Kept::new());
            let [x, y] = found.mv.map(|v| f64::from(v) / 4.0);
            assert!(
                (x - dx).abs() <= 0.25 && (y - dy).abs() <= 0.25,
                "{:?}",
                found.mv
            );
            assert_eq!(found.prediction, s.predict((0, 0), found.mv));
            // Partitions find the same for their part.
            let part: [[u8; 8]; 8] =
                std::array::from_fn(|y| std::array::from_fn(|x| block[8 + y][8 + x]));
            let from = (found.mv, &[][..]);
            let kept = Kept::new();
            let of_part = run(&s, &part, (8, 8), from, &kept);
            assert_eq!(of_part.prediction, s.predict((8, 8), of_part.mv));
            // A part's search keeps nothing for the others, the macroblock's does.
            assert!(kept.get().is_none());
            run(&s, &block, (0, 0), from, &kept);
            let again = run(&s, &part, (8, 8), from, &kept);
            assert_eq!(
                (again.mv, again.prediction),
                (of_part.mv, of_part.prediction)
            );
        }
        // The vector wanted is out of reach, so the nearest in it is as far as it goes.
        let s = Search::new(&w, (0, 0), 96, Lambda::new(10));
        assert_eq!(s.across, [-20, 100]);
        assert!(!s.reaches([-84, 0]) && !s.reaches([0, 164]) && s.reaches([-80, 160]));
    }

    #[test]
    fn a_brief_search_misses_few_shifts() {
        let wave = |x: i64, y: i64| {
            let (x, y) = (x as f64, y as f64);
            (128.0 + 60.0 * (x / 9.0 + y / 23.0).sin() + 50.0 * (y / 7.0 - x / 31.0).cos()) as u8
        };
        let strips = [0, 1, 2].map(|row| strip_of(6, row, |_, x, y| wave(x as i64, y as i64)));
        let w = Window::new((-32, 76), 3, |row| strips.get(row));
        let missed = |brief| {
            let shifts = (-8..=8).flat_map(|dx| (-8..=8).map(move |dy| [dx, dy]));
            let missed = shifts.filter(|&[dx, dy]| {
                let block: [[u8; 16]; 16] = std::array::from_fn(|y| {
                    std::array::from_fn(|x| wave(32 + x as i64 + dx, 16 + y as i64 + dy))
                });
                let whole = Search::new(&w, (32, 16), 96, Lambda::new(10));
                let s = Search { brief, ..whole };
                let [x, y] = s.nearest(&block, (0, 0), [0; 2], &[]).0;
                [i64::from(x), i64::from(y)] != [dx, dy]
            });
            missed.count()
        };
        // Of 289 whole ones. Without any diagonal neighbours it is 51.
        assert_eq!([false, true].map(missed), [7, 31]);
    }

    #[test]
    fn whatever_is_in_reach_is_held() {
        // Of a picture of one value every prediction is that value, past its sides too.
        let strips = [0, 1, 2].map(|row| strip_of(4, row, |_, _, _| 200));
        let w = Window::new((-48, 76), 3, |row| strips.get(row));
        for x in [0, 48] {
            let s = Search::new(&w, (x, 0), 64, Lambda::new(10));
            let [least, most] = s.across.map(|v| 4 * v);
            for mv in (least..=most).flat_map(|x| [-176, -175, 0, 159].map(|y| [x, y])) {
                assert!(s.reaches(mv));
                assert_eq!(s.predict((0, 0), mv), [[200; 16]; 16], "{mv:?}");
                assert_eq!(s.predict((8, 8), mv), [[200; 8]; 8], "{mv:?}");
            }
            let from = ([most, 0], &[][..]);
            let found = run(&s, &[[200; 8]; 8], (8, 8), from, &Kept::new());
            assert_eq!(found.prediction, [[200; 8]; 8]);
        }
    }
}
