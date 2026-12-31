//! A block's levels from its samples and its prediction in one go: the differences, the DCT
//! both ways, and each coefficient's level with the end of the block.

use super::Quick;
use crate::forward::Room;
use crate::simd::quant::Rule;

/// How coefficients become levels at one quantizer, for each size of transform: the rules
/// of `crate::quant` with a coefficient counted in steps.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Steps {
    /// What a coefficient at the scale of [`crate::forward::Forward`]'s is multiplied by to
    /// count in steps: one over the step.
    by: [f32; 4],
    /// The same for the first coefficient, whose step is its own.
    first_by: [f32; 4],
    /// What is added before rounding down, and the same for the first coefficient.
    round: [f32; 2],
    /// The steps below which a coefficient's level is 0: a level of ±1 isn't worth its bits.
    kept: [f32; 4],
    /// The same for the last level of a block, which costs more.
    last: [f32; 4],
    /// The largest level, and the first coefficient's.
    most: [[i32; 2]; 4],
}

impl Steps {
    /// The steps where `rules` gives, for a size, the rule of its coefficients, that of
    /// the first, and what the last level of ±1 must save.
    pub(crate) fn new(rules: impl Fn(usize) -> (Rule, Rule, f64)) -> Self {
        let mut steps = Self::default();
        for tx in 0..4 {
            let (rule, first, last) = rules(tx);
            // A level of 2 or more is kept whatever it is worth.
            let kept = |worth: f64| {
                let from = Rule { worth, ..rule }.kept_from() / rule.step;
                from.min(2.0 - rule.round) as f32
            };
            let set = |into: &mut [f32; 4], v: f32| into.get_mut(tx).map(|x| *x = v);
            set(&mut steps.by, (1.0 / rule.step) as f32);
            set(&mut steps.first_by, (1.0 / first.step) as f32);
            set(&mut steps.kept, kept(rule.worth));
            set(&mut steps.last, kept(last));
            if let Some(most) = steps.most.get_mut(tx) {
                *most = [rule.most, first.most];
            }
            steps.round = [rule.round as f32, first.round as f32];
        }
        steps
    }

    /// The steps below which a coefficient other than the first of the transform
    /// `4 << tx` wide gets no level, whatever its place.
    fn none_below(&self, tx: usize) -> f32 {
        let [round, _] = self.round;
        self.kept.get(tx).copied().unwrap_or(0.0).min(1.0 - round)
    }
}

/// What [`Quick::levels`] made of a block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Made {
    /// The end of the block: one more than the last place in the scan of a level that
    /// isn't 0.
    pub(crate) end: usize,
    /// How many rows of levels were written, from the first: the rest were left as they
    /// were, and would all be 0.
    pub(crate) rows: usize,
}

/// A block's differences between its samples and its prediction.
pub(crate) trait Differences {
    /// Each difference of the block `N` wide into `rows`, by rows; false, with nothing
    /// promised of `rows`, unless the block is of that size.
    fn fill<const N: usize>(&self, rows: &mut [[f32; N]]) -> bool;
}

impl Differences for (&[u16], &[u16]) {
    fn fill<const N: usize>(&self, rows: &mut [[f32; N]]) -> bool {
        let (source, pred) = *self;
        if source.len() != N * N || pred.len() != N * N {
            return false;
        }
        let samples = source
            .as_chunks::<N>()
            .0
            .iter()
            .zip(pred.as_chunks::<N>().0);
        for (row, (s, p)) in rows.iter_mut().zip(samples) {
            for ((v, &s), &p) in row.iter_mut().zip(s).zip(p) {
                *v = (i32::from(s) - i32::from(p)) as f32;
            }
        }
        true
    }
}

pub(in crate::forward) mod kernels;

impl Quick {
    /// The levels of the block `source` predicted as `pred`, `4 << tx` wide, into `levels`
    /// by rows, which must hold zeros; nothing, and an end of 0, unless each holds the
    /// block.
    pub(crate) fn levels(
        &self,
        block: (&[u16], &[u16]),
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        self.levels_of(&block, tx, steps, levels, room)
    }

    /// [`Quick::levels`] of a block whose differences `block` gives.
    pub(crate) fn levels_of(
        &self,
        block: &impl Differences,
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        // The same steps compiled for wider registers, where the processor has them.
        if let Some(made) = crate::simd::quick_levels(self, block, tx, steps, levels, room) {
            return made;
        }
        self.levels_plainly(block, tx, steps, levels, room)
    }

    /// [`Quick::levels_of`] with the instructions every processor has.
    pub(crate) fn levels_plainly(
        &self,
        block: &impl Differences,
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        use kernels::plain::made;
        match tx {
            0 => made::<4>(self, block, tx, steps, levels, room),
            1 => made::<8>(self, block, tx, steps, levels, room),
            2 => made::<16>(self, block, tx, steps, levels, room),
            _ => made::<32>(self, block, tx, steps, levels, room),
        }
    }

    /// [`Quick::levels_of`] compiled for AVX2: for `crate::simd` to call on a processor
    /// that has it.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    pub(crate) fn levels_widely(
        &self,
        block: &impl Differences,
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        use kernels::wide::made;
        match tx {
            0 => made::<4>(self, block, tx, steps, levels, room),
            1 => made::<8>(self, block, tx, steps, levels, room),
            2 => made::<16>(self, block, tx, steps, levels, room),
            _ => made::<32>(self, block, tx, steps, levels, room),
        }
    }

    /// Sets the level of the first coefficient, `first`, by its own step, and takes away
    /// the last levels of ±1 that aren't worth what a last level costs; the end of the
    /// block, `end` being [`kernels::plain::sized`]'s.
    pub(in crate::forward) fn ended<const W: usize>(
        &self,
        tx: usize,
        steps: &Steps,
        first: f32,
        (sizes, levels): (&[[f32; W]], &mut [[i32; W]]),
        end: i32,
    ) -> usize {
        let n = sizes.len().max(1);
        let [_, round] = steps.round;
        let [_, most] = steps.most.get(tx).copied().unwrap_or([0; 2]);
        let scale = self.scale.get(tx).and_then(|s| s.first()).copied();
        let by = steps.first_by.get(tx).copied().unwrap_or(0.0) * scale.unwrap_or(0.0).powi(2);
        let magnitude = ((first.abs() * by + round) as i32).min(most);
        if let Some(level) = levels.as_flattened_mut().first_mut() {
            *level = if first < 0.0 { -magnitude } else { magnitude };
        }
        let last = steps.last.get(tx).copied().unwrap_or(0.0);
        let mut end = end.max(0) as usize;
        let order = crate::tables::scan(tx);
        while end > 1 {
            let p = order.get(end - 1).map_or(0, |&p| usize::from(p));
            let size = sizes.get(p % n).and_then(|row| row.get(p / n));
            // A place in a row that holds no level has none.
            if let (Some(level), Some(&size)) = (
                levels.get_mut(p % n).and_then(|row| row.get_mut(p / n)),
                size,
            ) && *level != 0
            {
                if level.abs() != 1 || size >= last {
                    break;
                }
                *level = 0;
            }
            end -= 1;
        }
        if end > 1 {
            end
        } else {
            usize::from(magnitude != 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Made, Steps};
    use crate::forward::{Forward, Room};
    use crate::quant::{Quantizer, end_of_block};

    #[test]
    fn levels_from_samples_are_those_of_the_coefficients_but_at_the_edges() {
        let forward = Forward::quick();
        let quick = forward.quicker().unwrap();
        let mut state = 99u32;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below
        };
        for (depth, qindex, lambda) in [
            (8, 30, 4.0),
            (8, 120, 40.0),
            (8, 220, 300.0),
            (10, 140, 90.0),
        ] {
            let quantizer = Quantizer::new(depth, qindex);
            let steps = Steps::new(|tx| quantizer.rules(tx, lambda));
            let mut room = Room::default();
            for tx in 0..4 {
                let n = 4usize << tx;
                for spread in [3, 20, 150, 1 << depth] {
                    let pred: Vec<u16> = (0..n * n).map(|_| next(1 << depth) as u16).collect();
                    let source: Vec<u16> = pred
                        .iter()
                        .enumerate()
                        .map(|(i, &p)| {
                            let wave = (i % n * 3 + i / n) as u32 % spread;
                            (u32::from(p) + wave + next(spread)).saturating_sub(spread) as u16
                        })
                        .map(|s| s.min((1 << depth) - 1))
                        .collect();
                    let mut got = vec![0; n * n];
                    let made = quick.levels((&source, &pred), tx, &steps, &mut got, &mut room);
                    let end = made.end;
                    assert_eq!(end, end_of_block(&got, tx), "{tx} {spread}");
                    // No level lies past the rows said to be written.
                    assert!(got[made.rows * n..].iter().all(|&l| l == 0));
                    assert!(made.rows <= n && (end == 0) == (made.rows == 0));
                    // The same block through the whole matrix and the rule in `f64`.
                    let residual: Vec<i32> = source
                        .iter()
                        .zip(&pred)
                        .map(|(&s, &p)| i32::from(s) - i32::from(p))
                        .collect();
                    let mut coefficients = vec![0.0; n * n];
                    forward.transform(&residual, tx, 0, &mut coefficients);
                    let mut slow = vec![0; n * n];
                    let slow_end = quantizer.quantize_trimmed(&coefficients, tx, lambda, &mut slow);
                    // The two transforms differ by a few parts in ten thousand, so a level
                    // may fall the other side of an edge: by one, in a few places at most.
                    let apart = got.iter().zip(&slow).filter(|(a, b)| a != b).count();
                    assert!(got.iter().zip(&slow).all(|(a, b)| (a - b).abs() <= 1));
                    assert!(apart <= 1 + n * n / 64, "{tx} {spread}: {apart} apart");
                    assert!(apart > 0 || end == slow_end);
                }
            }
        }
    }

    #[test]
    fn a_block_of_another_size_gives_nothing() {
        let forward = Forward::quick();
        let quick = forward.quicker().unwrap();
        let quantizer = Quantizer::new(8, 100);
        let steps = Steps::new(|tx| quantizer.rules(tx, 20.0));
        let (source, pred) = (vec![200u16; 60], vec![0u16; 64]);
        let mut levels = vec![7; 64];
        let mut room = Room::default();
        let none = Made::default();
        let made = quick.levels((&source, &pred), 1, &steps, &mut levels, &mut room);
        assert_eq!(made, none);
        let made = quick.levels((&pred, &pred), 1, &steps, &mut levels[..60], &mut room);
        assert_eq!(made, none);
        assert_eq!(levels, [7; 64]);
    }

    #[test]
    fn levels_are_the_same_with_the_steps_compiled_for_wider_registers() {
        // On a processor with AVX2, `levels` goes through the steps compiled for it; the
        // plain ones must give the same levels, end, rows, and levels turned about.
        let forward = Forward::quick();
        let quick = forward.quicker().unwrap();
        let mut state = 4242u32;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below
        };
        let mut with_levels = 0;
        for (depth, qindex, lambda) in [(8, 20, 3.0), (8, 110, 40.0), (10, 200, 250.0)] {
            let quantizer = Quantizer::new(depth, qindex);
            let steps = Steps::new(|tx| quantizer.rules(tx, lambda));
            let (mut room, mut plain_room) = (Room::default(), Room::default());
            for round in 0..60 {
                let tx = round % 4;
                let n = 4usize << tx;
                let spread = [2, 9, 60, 1 << depth][(round / 4) % 4];
                let pred: Vec<u16> = (0..n * n).map(|_| next(1 << depth) as u16).collect();
                let source: Vec<u16> = pred
                    .iter()
                    .map(|&p| (u32::from(p) + next(spread)).saturating_sub(spread / 2) as u16)
                    .map(|s| s.min((1 << depth) - 1))
                    .collect();
                let block = (&source[..], &pred[..]);
                let (mut got, mut plain) = (vec![0; n * n], vec![0; n * n]);
                let made = quick.levels(block, tx, &steps, &mut got, &mut room);
                let plainly = quick.levels_plainly(&block, tx, &steps, &mut plain, &mut plain_room);
                assert_eq!(made, plainly, "{depth} {qindex} {tx} {spread}");
                assert_eq!(got, plain, "{depth} {qindex} {tx} {spread}");
                let turned = made.rows * n;
                assert_eq!(room.turned()[..turned], plain_room.turned()[..turned]);
                with_levels += usize::from(made.end > 1);
            }
        }
        assert!(with_levels > 60, "{with_levels}");
    }
}
