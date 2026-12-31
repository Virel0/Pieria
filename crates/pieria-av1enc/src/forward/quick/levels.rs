//! A block's levels from its samples and its prediction in one go: the differences, the DCT
//! both ways, and each coefficient's level with the end of the block.

use super::{Quick, turn};
use crate::forward::Room;
use crate::simd::quant::Rule;

/// How coefficients become levels at one quantizer, for each size of transform: the rules
/// of `crate::quant` with a coefficient counted in steps.
#[derive(Debug, Clone, Default)]
pub(crate) struct Steps {
    /// What each coefficient the passes leave is multiplied by to count in steps, by rows:
    /// its scale over the step.
    by: [Vec<f32>; 4],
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
    /// The steps of `quick`'s coefficients where `rules` gives, for a size, the rule of
    /// its coefficients, that of the first, and what the last level of ±1 must save.
    pub(crate) fn new(quick: &Quick, rules: impl Fn(usize) -> (Rule, Rule, f64)) -> Self {
        let mut steps = Self::default();
        for (tx, scale) in quick.scale.iter().enumerate() {
            let (rule, first, last) = rules(tx);
            let Some(&dc) = scale.first() else {
                continue;
            };
            let by = scale
                .iter()
                .flat_map(|&down| scale.iter().map(move |&across| down * across))
                .map(|s| (f64::from(s) / rule.step) as f32)
                .collect();
            // A level of 2 or more is kept whatever it is worth.
            let kept = |worth: f64| {
                let from = Rule { worth, ..rule }.kept_from() / rule.step;
                from.min(2.0 - rule.round) as f32
            };
            let set = |into: &mut [f32; 4], v: f32| into.get_mut(tx).map(|x| *x = v);
            set(
                &mut steps.first_by,
                (f64::from(dc * dc) / first.step) as f32,
            );
            set(&mut steps.kept, kept(rule.worth));
            set(&mut steps.last, kept(last));
            if let (Some(into), Some(most)) = (steps.by.get_mut(tx), steps.most.get_mut(tx)) {
                (*into, *most) = (by, [rule.most, first.most]);
            }
            steps.round = [rule.round as f32, first.round as f32];
        }
        steps
    }
}

impl Quick {
    /// The levels of the block `source` predicted as `pred`, `4 << tx` wide, into `levels`
    /// by rows, and the end of the block; nothing, and 0, unless each holds the block.
    pub(crate) fn levels(
        &self,
        (source, pred): (&[u16], &[u16]),
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> usize {
        let block = (source, pred);
        match tx {
            0 => self.made::<4>(block, tx, steps, levels, room),
            1 => self.made::<8>(block, tx, steps, levels, room),
            2 => self.made::<16>(block, tx, steps, levels, room),
            _ => self.made::<32>(block, tx, steps, levels, room),
        }
    }

    /// [`Quick::levels`] for a block `N` wide.
    fn made<const N: usize>(
        &self,
        (source, pred): (&[u16], &[u16]),
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> usize {
        let (levels, []) = levels.as_chunks_mut::<N>() else {
            return 0;
        };
        if levels.len() != N || source.len() != N * N || pred.len() != N * N {
            return 0;
        }
        let [x, spare] = &mut room.narrow;
        x.resize(N * N, 0.0);
        spare.resize(N * N, 0.0);
        room.turned.resize(N * N, 0);
        let (x, _) = x.as_chunks_mut::<N>();
        let (spare, _) = spare.as_chunks_mut::<N>();
        let (turned, _) = room.turned.as_chunks_mut::<N>();
        let rows = source
            .as_chunks::<N>()
            .0
            .iter()
            .zip(pred.as_chunks::<N>().0);
        for (row, (s, p)) in x.iter_mut().zip(rows) {
            for ((v, &s), &p) in row.iter_mut().zip(s).zip(p) {
                *v = (i32::from(s) - i32::from(p)) as f32;
            }
        }
        self.columns(x, spare);
        turn(x, spare);
        self.columns(spare, x);
        // The coefficients are in `spare`, turned about; `x` takes their sizes in steps.
        let end = self.sized(spare, tx, steps, (x, turned));
        let first = spare.as_flattened().first().copied().unwrap_or(0.0);
        let end = Self::ended(tx, steps, first, (x, turned), end);
        if end > 0 {
            turn(turned, levels);
        }
        end
    }

    /// The level of each of `coefficients` into `levels` with its size in steps into
    /// `sizes`, all turned about, the first coefficient's but a guess; and one more than
    /// the last place in the scan of a level that isn't 0, the first left out.
    fn sized<const N: usize>(
        &self,
        coefficients: &[[f32; N]],
        tx: usize,
        steps: &Steps,
        (sizes, levels): (&mut [[f32; N]], &mut [[i32; N]]),
    ) -> i32 {
        let (Some(by), Some(places)) = (steps.by.get(tx), self.places.get(tx)) else {
            return 0;
        };
        let [round, _] = steps.round;
        let kept = steps.kept.get(tx).copied().unwrap_or(0.0);
        let [most, _] = steps.most.get(tx).copied().unwrap_or([0; 2]);
        let mut ends = [0i32; N];
        let rows = coefficients.iter().zip(by.as_chunks::<N>().0);
        let into = sizes.iter_mut().zip(levels.iter_mut());
        for (((c, by), places), (sizes, levels)) in rows.zip(places.as_chunks::<N>().0).zip(into) {
            let lanes = c.iter().zip(by).zip(places).zip(sizes.iter_mut());
            for ((((&c, &by), &place), size), (level, end)) in
                lanes.zip(levels.iter_mut().zip(&mut ends))
            {
                *size = c.abs() * by;
                // Never below zero, so the conversion's rounding toward zero is its floor.
                let magnitude = ((*size + round) as i32).min(most);
                let magnitude = if *size < kept { 0 } else { magnitude };
                let sign = (c.to_bits() as i32) >> 31;
                *level = (magnitude ^ sign) - sign;
                *end = (*end).max(if magnitude != 0 { place } else { 0 });
            }
        }
        ends.iter().fold(0, |most, &end| most.max(end))
    }

    /// Sets the level of the first coefficient, `first`, by its own step, and takes away
    /// the last levels of ±1 that aren't worth what a last level costs; the end of the
    /// block, `end` being [`Quick::sized`]'s.
    fn ended<const N: usize>(
        tx: usize,
        steps: &Steps,
        first: f32,
        (sizes, levels): (&[[f32; N]], &mut [[i32; N]]),
        end: i32,
    ) -> usize {
        let [_, round] = steps.round;
        let [_, most] = steps.most.get(tx).copied().unwrap_or([0; 2]);
        let by = steps.first_by.get(tx).copied().unwrap_or(0.0);
        let magnitude = ((first.abs() * by + round) as i32).min(most);
        if let Some(level) = levels.as_flattened_mut().first_mut() {
            *level = if first < 0.0 { -magnitude } else { magnitude };
        }
        let last = steps.last.get(tx).copied().unwrap_or(0.0);
        let mut end = end.max(0) as usize;
        let order = crate::tables::scan(tx);
        while end > 1 {
            let p = order.get(end - 1).map_or(0, |&p| usize::from(p));
            let at = |rows: &[[f32; N]]| rows.get(p % N).and_then(|row| row.get(p / N)).copied();
            let size = at(sizes).unwrap_or(0.0);
            let Some(level) = levels.get_mut(p % N).and_then(|row| row.get_mut(p / N)) else {
                break;
            };
            if *level != 0 {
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
    use super::Steps;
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
            let steps = Steps::new(quick, |tx| quantizer.rules(tx, lambda));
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
                    let end = quick.levels((&source, &pred), tx, &steps, &mut got, &mut room);
                    assert_eq!(end, end_of_block(&got, tx), "{tx} {spread}");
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
        let steps = Steps::new(quick, |tx| quantizer.rules(tx, 20.0));
        let (source, pred) = (vec![200u16; 60], vec![0u16; 64]);
        let mut levels = vec![7; 64];
        let mut room = Room::default();
        assert_eq!(
            quick.levels((&source, &pred), 1, &steps, &mut levels, &mut room),
            0
        );
        assert_eq!(
            quick.levels((&pred, &pred), 1, &steps, &mut levels[..60], &mut room),
            0
        );
        assert_eq!(levels, [7; 64]);
    }
}
