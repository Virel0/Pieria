//! How much better pictures are worth coding because others are predicted from them.
//!
//! What a macroblock loses is lost again where later ones are predicted from it, so its quality
//! counts for theirs as well: Yang, Zhu, Fan and Peng, "Source distortion temporal propagation
//! model for motion compensated video coding optimization" (IEEE Transactions on Circuits and
//! Systems for Video Technology, 2013). How much of it is follows here from the rate of Gaussian
//! noise, `log2(1 + E / D)` halves of a bit at the distortion `D` for a prediction that misses the
//! source by the mean square `E` (Shannon, 1948, part V). A loss in the prediction adds to `E`, and
//! costs `1 / (D + E)` where one in the macroblock itself saves `1 / D`: the share `D / (D + E)` of
//! it is handed on. All of it is where the source stands still, and next to nothing where a
//! prediction does little.
//!
//! So a macroblock whose loss counts `1 + k` times in all is best coded where the slope of its rate
//! is as much steeper: finer by a number of steps for each doubling of that. The model has it
//! at three, a step being a third of a doubling of the distortion. As later pictures are coded
//! coarser for it and predictions change, fewer do best, and fewer yet within a picture, whose
//! macroblocks already follow their detail ([`crate::even`]).

use crate::look::{Look, NOTHING, rate};
use crate::params::PYRAMID;

/// The samples a macroblock has on a side at half size.
const SIDE: i32 = 8;

/// The steps for each doubling of a macroblock's worth against its picture's others, and of a
/// picture's: what did best of 0 to 3 on the benchmark's clips.
const OWN: i32 = 1;
const ALL: f64 = 2.0;

/// The doublings that the offsets of key and of P pictures already stand for.
const USUAL_KEY: f64 = 1.5;
const USUAL: f64 = 0.75;

/// The binary point of a worth where its logarithm is taken, and the most there is.
const POINT: u32 = 10;
const MOST: f32 = 1000.0;

/// What a picture's macroblocks are worth.
#[derive(Debug, Default)]
pub(crate) struct Worth {
    /// The doublings of each, in 64ths, from their mean.
    own: Vec<i32>,
    /// Their mean, in doublings.
    all: f64,
}

impl Worth {
    /// The bytes it takes for each macroblock.
    pub(crate) const MEMORY: usize = size_of::<i32>();

    /// How many 4096ths of a step finer macroblock `at` is to be than its picture: 0 on average.
    pub(crate) fn finer(&self, at: usize) -> i32 {
        64 * OWN * self.own.get(at).copied().unwrap_or(0)
    }

    /// How many steps coarser a `key` picture, or a P picture, is to be than they are usually.
    pub(crate) fn coarser(&self, key: bool) -> f64 {
        let usual = if key { USUAL_KEY } else { USUAL };
        (ALL * (usual - self.all)).clamp(-4.0, 4.0)
    }
}

/// What the first of `looks` is worth: a key or P picture, those shown after it up to the next
/// key picture following. Every `run`th of them is taken for a P picture predicted from the one
/// before, and the last of them too; those between are predicted from both sides. `distortion` is
/// the mean square of what coding loses.
pub(crate) fn worth(looks: &[&Look], run: usize, distortion: f32) -> Worth {
    let Some(size) = looks.first().map(|look| look.size()) else {
        return Worth::default();
    };
    let distortion = (SIDE * SIDE) as f32 * distortion;
    let mut more = vec![0.0; size.0 * size.1];
    let mut end = looks.len() - 1;
    while end > 0 {
        let start = (end - 1) / run * run;
        more = handed(
            looks.get(start..=end).unwrap_or_default(),
            &more,
            distortion,
        );
        end = start;
    }
    let more = smooth(&more, size.0);
    let of = |&more: &f32| rate((more.min(MOST) * (1 << POINT) as f32) as u32, POINT) as i32;
    let mut own: Vec<i32> = more.iter().map(of).collect();
    let sum: i64 = own.iter().map(|&v| i64::from(v)).sum();
    let mean = (sum / own.len().max(1) as i64) as i32;
    own.iter_mut().for_each(|v| *v -= mean);
    Worth {
        own,
        all: f64::from(mean) / 64.0,
    }
}

/// How many times more the losses of the first of `looks` count for the last one, those between,
/// and the ones after, for which the last one's count `after` times more.
fn handed(looks: &[&Look], after: &[f32], distortion: f32) -> Vec<f32> {
    let mut out = vec![0.0; after.len()];
    let Some((first, later)) = looks.split_first() else {
        return out;
    };
    let (columns, rows) = first.size();
    let share = |left: f32| distortion / (distortion + left);
    let count = later.len();
    for (at, &after) in after.iter().enumerate() {
        let mut place = [at % columns, at / columns].map(|n| SIDE * n as i32);
        let mut left = 0.0;
        // What is left where it is found in each picture on the way.
        let mut found = [0.0; PYRAMID];
        let traced = later.iter().rev().enumerate().all(|(n, look)| {
            let nearest =
                |v: i32, count: usize| ((v + SIDE / 2) / SIDE).clamp(0, count as i32 - 1) as usize;
            let (mv, squares) = look.moved((nearest(place[0], columns), nearest(place[1], rows)));
            left += squares as f32;
            place = [place[0] + i32::from(mv[0]), place[1] + i32::from(mv[1])];
            if let Some(found) = found.get_mut(n) {
                *found = left;
            }
            squares != NOTHING
        });
        if !traced {
            continue;
        }
        // A picture between has half its prediction from each side.
        let between = found.get(..count - 1).unwrap_or_default();
        let halves =
            |of: &dyn Fn(f32) -> f32| between.iter().map(|&l| share(of(l)) / 2.0).sum::<f32>();
        let own = 1.0 + after + halves(&|found| found);
        let more = share(left) * own + halves(&|found| left - found);
        spread(&mut out, (columns, rows), place, more);
    }
    out
}

/// Adds `more` to the macroblocks that the block at `place` lies on, by the share of it on each.
fn spread(out: &mut [f32], (columns, rows): (usize, usize), place: [i32; 2], more: f32) {
    let sides = |v: i32| {
        let (at, past) = (v.div_euclid(SIDE), v.rem_euclid(SIDE));
        [(at, SIDE - past), (at + 1, past)]
    };
    let [across, down] = place.map(sides);
    for (row, tall) in down {
        for (column, wide) in across {
            let inside = (0..columns as i32).contains(&column) && (0..rows as i32).contains(&row);
            let at = inside.then(|| row as usize * columns + column as usize);
            if let Some(sum) = at.and_then(|at| out.get_mut(at)) {
                *sum += more * (tall * wide) as f32 / (SIDE * SIDE) as f32;
            }
        }
    }
}

/// Each of `values`, in rows of `columns`, by quarters and a half with those on both sides of it,
/// across and down, as a vector says no more than about where a macroblock is found.
fn smooth(values: &[f32], columns: usize) -> Vec<f32> {
    let blend = |a: f32, b: f32, c: f32| (a + 2.0 * b + c) / 4.0;
    let mut across = Vec::with_capacity(values.len());
    for row in values.chunks_exact(columns.max(1)) {
        let before = row.iter().take(1).chain(row);
        let after = row.iter().skip(1).chain(row.last());
        across.extend(
            before
                .zip(row)
                .zip(after)
                .map(|((&a, &b), &c)| blend(a, b, c)),
        );
    }
    let last = across.len().saturating_sub(columns);
    let before = across.iter().take(columns).chain(&across);
    let after = across.iter().skip(columns).chain(across.iter().skip(last));
    let down = before.zip(&across).zip(after);
    down.map(|((&a, &b), &c)| blend(a, b, c)).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::plane::Source;

    /// Pictures of 8 × 6 macroblocks looked at, picture `n` with samples `of(n, x, y)`.
    fn looks(count: usize, of: impl Fn(usize, usize, usize) -> u8) -> Vec<Arc<Look>> {
        let mut all: Vec<Arc<Look>> = Vec::new();
        for n in 0..count {
            let at = (0..96).flat_map(|y| (0..128).map(move |x| (x, y)));
            let source = Source {
                y: at.map(|(x, y)| of(n, x, y)).collect(),
                c: Vec::new(),
                width: 128,
            };
            let look = Look::new(&source, (8, 6));
            look.measure(all.last().map(|look| &**look));
            all.push(Arc::new(look));
        }
        all
    }

    fn of(looks: &[Arc<Look>], run: usize) -> Worth {
        let looks: Vec<&Look> = looks.iter().map(|look| &**look).collect();
        worth(&looks, run, 20.0)
    }

    /// Two by two samples of noise, another for each `n`.
    fn noise(n: usize, x: usize, y: usize) -> u8 {
        let v = (x / 2 * 7919 + y / 2 * 104_729 + n * 15_485_863 + 11) as u32;
        let v = (v ^ v >> 15).wrapping_mul(0x9E37_79B1);
        ((v ^ v >> 13).wrapping_mul(0x85EB_CA6B) >> 24) as u8
    }

    #[test]
    fn a_picture_is_worth_more_the_more_is_predicted_from_it() {
        let still = looks(12, |_, x, y| noise(0, x, y));
        let new = looks(12, noise);
        // In a still scene each P picture counts once more, and each B picture between, whose
        // losses aren't handed on, for its half.
        for (count, run, doublings) in [(1, 1, 0.0), (2, 1, 1.0), (4, 1, 2.0), (3, 2, 1.585)] {
            let all = of(&still[..count], run).all;
            assert!((all - doublings).abs() < 0.1, "{count} by {run}: {all}");
        }
        assert!(of(&new, 1).all < 0.2);
        // So one is coded finer than usual, and the other coarser.
        for key in [false, true] {
            assert!(of(&still, 4).coarser(key) < -1.0 && of(&new, 4).coarser(key) > 1.0);
        }
        assert_eq!(Worth::default().coarser(true), 2.0 * USUAL_KEY);
        assert!(of(&[], 1).own.is_empty());
    }

    #[test]
    fn macroblocks_are_finer_where_later_ones_come_from() {
        // The left half stands still, and the right one is new every time.
        let half = looks(9, |n, x, y| noise(if x < 64 { 0 } else { n }, x, y));
        let worth = of(&half, 4);
        let row: Vec<i32> = (16..24).map(|at| worth.finer(at)).collect();
        assert!(row[..3].iter().all(|&f| f > 2048), "{row:?}");
        assert!(row[5..].iter().all(|&f| f < -2048), "{row:?}");
        let sum: i32 = (0..48).map(|at| worth.finer(at)).sum();
        assert!(sum.abs() < 48 * 64, "{sum}");
        assert_eq!(worth.finer(48), 0);
        // Waves of 32 samples that go 16 to the right each time are worth something where they
        // are in the first picture, not where they are in the last.
        let patch = |n: usize, x: usize, y: usize| {
            let from = 16 * n;
            let on = (from..from + 32).contains(&x) && (32..64).contains(&y);
            let wave = |x: usize| 128.0 + 100.0 * (x as f64 / 9.0 + y as f64 / 14.0).sin();
            if on {
                wave(x - from) as u8
            } else {
                noise(n + 1, x, y)
            }
        };
        let worth = of(&looks(9, patch), 1);
        let row: Vec<i32> = (24..32).map(|at| worth.finer(at)).collect();
        let most = row.iter().max().unwrap();
        assert!(row[0] == *most && *most > 4096, "{row:?}");
        assert!(row[4..].iter().all(|&f| f < 0), "{row:?}");
    }
}
