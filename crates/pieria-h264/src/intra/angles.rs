//! The directional modes of 4x4 and 8x8 intra prediction, 3 to 8 (8.3.1.2.4 to 8.3.1.2.9 and
//! 8.3.2.2.5 to 8.3.2.2.10).

use super::{Around, At};
use crate::sample::Sample;

impl At {
    /// Writes the NxN block whose even rows are copied off `lines[0]` and odd ones off
    /// `lines[1]`, the first of each from place `first` and each after `step` places on: as
    /// [`At::write`] does.
    #[inline(always)]
    fn write_off<S: Sample, const N: usize>(
        self,
        plane: &mut [S],
        lines: [&[S; LINE]; 2],
        first: [usize; 2],
        step: isize,
    ) {
        let mut rest = plane.get_mut(self.offset..).unwrap_or_default();
        let ([even, odd], [mut k, mut next]) = (lines, first);
        for y in 0..N {
            let from = std::mem::take(&mut rest);
            let line = if y % 2 == 0 { even } else { odd };
            let row = line.get(k..).and_then(|l| l.first_chunk::<N>());
            let (Some(to), Some(row)) = (from.first_chunk_mut::<N>(), row) else {
                return;
            };
            *to = *row;
            (k, next) = (next, k.wrapping_add_signed(step));
            rest = from.get_mut(self.stride..).unwrap_or_default();
        }
    }
}

/// The longest line of samples a directional mode reads its block off: 3N + 2 for N = 8.
pub(super) const LINE: usize = 26;

/// The samples around an NxN block as one line, and its two filters. The line runs up the
/// left side, through the corner and along the top: `e[N − 1 − y]` is p[−1, y], `e[N]` the
/// corner, `e[N + 1 + x]` p[x, −1] for x to 2N − 1, and that last sample once more. `f2[k]`
/// is the rounded mean of `e[k]` and `e[k + 1]`, `f3[k]` that of `e[k − 1]`, twice `e[k]` and
/// `e[k + 1]`: every sample the directional modes 3 to 7 predict is one of them.
pub(super) fn filters<S: Sample, const T: usize, const N: usize>(
    p: &Around<T, N>,
) -> ([S; LINE], [S; LINE]) {
    let mut e = [0i32; LINE];
    let (side, rest) = e.split_at_mut(N);
    for (v, &l) in side.iter_mut().zip(p.left.iter().rev()) {
        *v = l;
    }
    let last = p.top.last().copied().unwrap_or(0);
    let along = [p.corner].into_iter().chain(p.top).chain([last]);
    for (v, t) in rest.iter_mut().zip(along) {
        *v = t;
    }
    let (mut f2, mut f3) = ([S::default(); LINE], [S::default(); LINE]);
    for ((w, two), three) in e.windows(3).zip(f2.iter_mut()).zip(f3.iter_mut().skip(1)) {
        if let [a, b, c] = *w {
            *two = S::of((a + b + 1) >> 1);
            *three = S::of((a + 2 * b + c + 2) >> 2);
        }
    }
    (f2, f3)
}

/// Fills `to` with samples of `a` and `b` by turns, as far as they go.
#[inline(always)]
pub(super) fn turns<S: Copy>(to: &mut [S], a: &[S], b: &[S]) {
    for (pair, (&a, &b)) in to.as_chunks_mut::<2>().0.iter_mut().zip(a.iter().zip(b)) {
        *pair = [a, b];
    }
}

/// Predicts the NxN block at `at` with directional mode `mode`, 3 to 8, from the samples `p`
/// around it, each row copied whole off a line of samples: along one of these the clauses'
/// formulas (8.3.1.2.4 to 8.3.1.2.9, 8.3.2.2.5 to 8.3.2.2.10) go by one sum of x and y, `x + y`
/// going down and left, `x − y` down and right, `2x − y` for vertical-right, `2y − x` for
/// horizontal-down, `2x + y` for vertical-left and `x + 2y` for horizontal-up. The even rows
/// and the odd ones each have their line and their first row's place in it, and each row after
/// starts the same number of samples on from the last of its kind.
pub(super) fn directional_rows<S: Sample, const T: usize, const N: usize>(
    plane: &mut [S],
    at: At,
    p: &Around<T, N>,
    mode: u8,
) {
    if mode > 7 {
        // Down the left side: p[−1, y], its last sample again past the block.
        let left = |y: usize| p.left.get(y.min(N - 1)).copied().unwrap_or(0);
        let mut line = [S::default(); LINE];
        for (i, pair) in line.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let [a, b, c] = [left(i), left(i + 1), left(i + 2)];
            *pair = [S::of((a + b + 1) >> 1), S::of((a + 2 * b + c + 2) >> 2)];
        }
        return at.write_off::<S, N>(plane, [&line; 2], [0, 2], 4);
    }
    let (f2, f3) = filters::<S, T, N>(p);
    let (two, three) = (f2.split_at(N).1, f3.split_at(N).1);
    match mode {
        3 => at.write_off::<S, N>(plane, [&f3; 2], [N + 2, N + 3], 2),
        4 => at.write_off::<S, N>(plane, [&f3; 2], [N, N - 1], -2),
        5 => {
            // Where 2x − y is below −1 the samples are those down the left side, every other.
            let first = N / 2 - 1;
            let mut lines = [[S::default(); LINE]; 2];
            let [even, odd] = &mut lines;
            for (i, pair) in f3.as_chunks::<2>().0.iter().skip(1).take(first).enumerate() {
                if let (Some(a), Some(b)) = (odd.get_mut(i), even.get_mut(i)) {
                    [*a, *b] = *pair;
                }
            }
            for (line, from) in [(even, two), (odd, three)] {
                for (v, &f) in line.iter_mut().skip(first).zip(from).take(N) {
                    *v = f;
                }
            }
            let [even, odd] = &lines;
            at.write_off::<S, N>(plane, [even, odd], [first; 2], -1);
        }
        6 => {
            // From the lowest row's first sample up the left side and on along the top.
            let mut line = [S::default(); LINE];
            let (side, top) = line.split_at_mut(2 * N);
            turns(side, &f2, f3.split_at(1).1);
            for (v, &f) in top.iter_mut().zip(three.iter().skip(1)) {
                *v = f;
            }
            at.write_off::<S, N>(plane, [&line; 2], [2 * N - 2, 2 * N - 4], -4);
        }
        _ => at.write_off::<S, N>(plane, [&f2, &f3], [N + 1, N + 2], 1),
    }
}
