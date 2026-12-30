//! How finely each part of a picture is coded against the picture: finer where later pictures
//! are predicted from it, and where it is smooth.
//!
//! What a block loses is lost again where later ones are predicted from it, so its quality
//! counts for theirs as well (Yang, Zhu, Fan and Peng 2013). How much of it does follows from
//! the rate of Gaussian noise, `log2(1 + E / D)` halves of a bit at the distortion `D` for a
//! prediction that misses the picture by the mean square `E` (Shannon 1948): the share
//! `D / (D + E)` of a loss is handed on. All of it is where the picture stands still, and next
//! to nothing where a prediction does little. `pieria-h264enc` has the same for its
//! macroblocks.
//!
//! What an error looks like depends on the variance of the block it is in, and SSIM (Wang,
//! Bovik, Sheikh and Simoncelli 2004) divides by it, so a block's quantiser follows the
//! logarithm of that too (Yeo, Tan and Tan 2013).

use crate::look::{Look, NOTHING, rate};

/// The half samples a block of 16x16 has on a side at half size.
const SIDE: i32 = 16;

/// How many of them there are.
const SAMPLES: f32 = 64.0;

/// The most pictures from one that B pictures are between to the next.
const RUN: usize = 4;

/// The steps for each doubling of what a coding tree block's parts are worth against the
/// picture's others, as `pieria-h264enc` has them, and of the picture's worth against what is
/// usual where it is held to a bit rate, and the most it differs from that.
const OWN: f64 = 1.0;
const ALL: f64 = 3.0;
const FAR_HELD: f64 = 6.0;

/// The same where blocks of 16 have a quantiser each, and the most a picture and a block differ
/// from what is usual. The theory asks for three steps for each doubling, which is best for key
/// pictures. P pictures get less: with three, a still scene took far more bits for the SSIM it
/// gained than a moving one beside it would have.
const OWN_BLOCK: f64 = 2.0;
const ALL_KEY: f64 = 3.0;
const ALL_P: f64 = 2.0;
const FAR_PICTURE: f64 = 10.0;
const FAR_BLOCK: f64 = 8.0;

/// The doublings that the offsets of key and of P pictures already stand for.
const USUAL_KEY: f64 = 1.5;
const USUAL: f64 = 0.75;

/// The steps for each doubling of a block's variance against the picture's others, and the most
/// a coding tree block differs from its picture either way. Held to a rate a block of 16 has
/// fewer: 0.9 gives smooth ones bits that SSIM counts and VMAF hardly does, and with 0.75 SSIM
/// stays as it was.
const DETAIL: f64 = 0.9;
const DETAIL_HELD: f64 = 0.75;
const FAR: f64 = 3.0;

/// The binary point of a worth where its logarithm is taken, and the most there is.
const POINT: u32 = 10;
const MOST: f32 = 1000.0;

/// How the blocks of a picture, and the picture, are coded against others of its kind.
#[derive(Debug, Clone, Default)]
pub(crate) struct Worth {
    /// How many doublings more than the picture's mean each block of 16x16 counts for, in
    /// 64ths, line by line.
    own: Vec<i32>,
    /// Their mean, in doublings.
    all: f64,
}

impl Worth {
    /// How many steps coarser a `key` picture, or a P picture, is to be than they are usually.
    pub(crate) fn coarser(&self, key: bool) -> f64 {
        let usual = if key { USUAL_KEY } else { USUAL };
        (ALL * (usual - self.all)).clamp(-FAR_HELD, FAR_HELD)
    }

    /// The same at a constant quality.
    pub(crate) fn coarser_by_all(&self, key: bool) -> f64 {
        let (usual, steps) = if key {
            (USUAL_KEY, ALL_KEY)
        } else {
            (USUAL, ALL_P)
        };
        (steps * (usual - self.all)).clamp(-FAR_PICTURE, FAR_PICTURE)
    }

    /// The steps each block of 16 is coded coarser than its picture, of which `look` is known,
    /// line by line, in 64ths, in a stream that is `held` to a rate or not.
    pub(crate) fn fine(&self, look: &Look, held: bool) -> Vec<i16> {
        let by = if held { DETAIL_HELD } else { DETAIL };
        let (columns, rows) = look.size();
        let far = 64.0 * FAR_BLOCK;
        let steps = (0..columns * rows).map(|at| {
            let own = f64::from(self.own.get(at).copied().unwrap_or(0));
            let detail = f64::from(look.detail(at));
            (by * detail - OWN_BLOCK * own).clamp(-far, far) as i16
        });
        steps.collect()
    }

    /// The steps each coding tree block of 64 is coded coarser than its picture, of which
    /// `look` is known, line by line.
    pub(crate) fn steps(&self, look: &Look) -> Vec<i8> {
        let (columns, rows) = look.size();
        let mut out = Vec::new();
        for y in (0..rows.max(1)).step_by(4) {
            for x in (0..columns).step_by(4) {
                let (mut sum, mut count) = (0.0, 0.0);
                for line in y..(y + 4).min(rows) {
                    for at in (line * columns + x)..(line * columns + (x + 4).min(columns)) {
                        let own = f64::from(self.own.get(at).copied().unwrap_or(0));
                        let detail = f64::from(look.detail(at));
                        sum += (DETAIL * detail - OWN * own) / 64.0;
                        count += 1.0;
                    }
                }
                let mean: f64 = sum / f64::max(count, 1.0);
                out.push((mean.clamp(-FAR, FAR) + 64.5).floor() as i8 - 64);
            }
        }
        out
    }
}

/// What the first of `looks` is worth, a key or P picture, those shown after it up to the next
/// key picture following. Every fourth of them is taken for a P picture predicted from the one
/// before, and the last too; those between are predicted from both sides. `distortion` is the
/// mean square of what coding loses.
pub(crate) fn worth(looks: &[&Look], run: usize, distortion: f32) -> Worth {
    let Some(size) = looks.first().map(|look| look.size()) else {
        return Worth::default();
    };
    let distortion = SAMPLES * distortion;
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
    let of = |&more: &f32| rate((more.min(MOST) * (1 << POINT) as f32) as u32, POINT) as i32;
    let mut own: Vec<i32> = smooth(&more, size.0).iter().map(of).collect();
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
        let mut found = [0.0; RUN];
        let traced = later.iter().rev().enumerate().all(|(n, look)| {
            let nearest =
                |v: i32, count: usize| ((v + SIDE / 2) / SIDE).clamp(0, count as i32 - 1) as usize;
            let (mv, squares) =
                look.moved(nearest(place[1], rows) * columns + nearest(place[0], columns));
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

/// Adds `more` to the blocks that the block at `place` lies on, by the share of it on each.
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
/// across and down, as a vector says no more than about where a block is found.
fn smooth(values: &[f32], columns: usize) -> Vec<f32> {
    let blend = |a: f32, b: f32, c: f32| (a + 2.0 * b + c) / 4.0;
    let mut across = Vec::with_capacity(values.len());
    for row in values.chunks_exact(columns.max(1)) {
        let before = row.iter().take(1).chain(row);
        let after = row.iter().skip(1).chain(row.last());
        let three = before.zip(row).zip(after);
        across.extend(three.map(|((&a, &b), &c)| blend(a, b, c)));
    }
    let last = across.len().saturating_sub(columns);
    let before = across.iter().take(columns).chain(&across);
    let after = across.iter().skip(columns).chain(across.iter().skip(last));
    let down = before.zip(&across).zip(after);
    down.map(|((&a, &b), &c)| blend(a, b, c)).collect()
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;

    use super::*;
    use crate::params::Shape;
    use crate::plane::Source;

    /// The looks at `count` pictures of 128x128 whose samples `of` gives by number and place.
    fn looks(count: usize, of: impl Fn(usize, usize, usize) -> u8) -> Vec<Look> {
        let shape = Shape::new([128, 128], 8, [25, 1], 3, &Limits::default()).unwrap();
        let mut all: Vec<Look> = Vec::new();
        for n in 0..count {
            let at = (0..128).flat_map(|y| (0..128).map(move |x| (x, y)));
            let y: Vec<u8> = at.map(|(x, y)| of(n, x, y)).collect();
            let source = Source::<u8>::new(&shape, &y, &[128; 128 * 64]);
            let before = all.last().map(|look| &*look.half);
            all.push(Look::new(&source, 8, before, false));
        }
        all
    }

    fn of(looks: &[Look], run: usize) -> Worth {
        worth(&looks.iter().collect::<Vec<_>>(), run, 20.0)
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
        assert!(of(&[], 1).own.is_empty());
    }

    #[test]
    fn blocks_are_finer_where_later_ones_come_from_and_where_they_are_smooth() {
        // The left half stands still, and the right one is new every time.
        let half = looks(9, |n, x, y| noise(if x < 64 { 0 } else { n }, x, y));
        let steps = of(&half, 4).steps(&half[0]);
        assert_eq!(steps.len(), 4);
        assert!(steps[0] < 0 && steps[1] > 0, "{steps:?}");
        assert_eq!((steps[0], steps[1]), (steps[2], steps[3]));
        // The upper half has little detail and the lower a lot, whatever comes after.
        let flat = looks(1, |_, x, y| {
            let v = noise(0, x, y);
            if y < 64 { 120 + v / 16 } else { v }
        });
        let steps = Worth::default().steps(&flat[0]);
        assert_eq!(steps, [-3, -3, 3, 3]);
        // With as much detail all over none differs.
        let even = looks(1, |_, x, y| noise(0, x, y));
        assert_eq!(Worth::default().steps(&even[0]), [0; 4]);
    }
}
